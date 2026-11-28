#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Inspect launch prerequisites and cache namespaces without launching or writing the live cache."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()

def require(ok, message):
    if not ok:
        raise ValueError(message)

def cache_counts(cache, requests):
    if not cache.is_dir() or cache.is_symlink():
        return {"exists": False, "ready": 0, "refused": 0, "pending": len(requests)}
    ready = refused = 0
    for key in requests:
        output = cache / (key + ".cso")
        stamp = cache / (key + ".sha256")
        refusal = cache / (key + ".unsupported")
        def regular(path):
            return path.is_file() and not path.is_symlink()
        if regular(output) and output.stat().st_size and regular(stamp):
            try:
                valid = re.fullmatch(r"[a-f0-9]{64}", stamp.read_text().strip()) is not None
            except (OSError, UnicodeError):
                valid = False
            if valid:
                ready += 1
                continue
        if regular(refusal):
            try:
                if refusal.read_text() == key:
                    refused += 1
            except (OSError, UnicodeError):
                pass
    return {"exists": True, "ready": ready, "refused": refused,
            "pending": len(requests) - ready - refused}

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("prefix", "executable", "proton", "backend-manifest",
                 "reference-compiler", "qualified-provider", "output"):
        parser.add_argument("--"+name, type=Path, required=True)
    parser.add_argument("--expected-fingerprint", required=True)
    parser.add_argument("--provider-sha256", required=True)
    parser.add_argument("--xmem-sha256", required=True)
    parser.add_argument("--qualified-sha256", required=True)
    parser.add_argument("--minimum-ready", type=int, default=0)
    parser.add_argument("--minimum-total", type=int, default=0)
    parser.add_argument("--maximum-pending", type=int, default=0)
    a = parser.parse_args()
    root = Path(__file__).resolve().parents[2]
    engine = root / "engine"
    sys.path.insert(0, str(engine))
    from project_tuxbox.shader_prep import SOURCE_CACHE
    from project_tuxbox.runtime_shaders import snapshot_compiler_cache, REQUEST_PATTERNS
    from project_tuxbox.scarlett_prep import scarlett_requests
    out = a.output.resolve()
    prefix = a.prefix.resolve()
    require(not out.exists() and not out.is_relative_to(prefix) and not out.is_relative_to(engine),
            "output must be new and outside engine and prefix")
    require(min(a.minimum_ready, a.minimum_total, a.maximum_pending) >= 0, "negative coverage limit")
    out.mkdir(parents=True, mode=0o700)
    report = {"scope": "read-only launch preflight; cache metadata counts, not content revalidation",
              "compilers": {}, "errors": [], "launch_executed": False, "passed": False}
    try:
        provider = engine / "build/d3d12-smoke/d3d12_xs.dll"
        xmem = engine / "build/xmem-smoke/xmem.dll"
        http = xmem.with_name("tuxbox_xhttp.dll")
        report["provider_sha256"] = sha(provider)
        report["xmem_sha256"] = sha(xmem)
        report["http_sha256"] = sha(http)
        report["qualified_backup_sha256"] = sha(a.qualified_provider)
        require(report["provider_sha256"] == a.provider_sha256, "instrumented provider changed")
        require(report["xmem_sha256"] == a.xmem_sha256, "XMem changed")
        require(report["qualified_backup_sha256"] == a.qualified_sha256, "GPU-qualified backup changed")
        manifest = json.loads(a.backend_manifest.read_text())
        driver = subprocess.check_output(
            ["nvidia-smi", "--query-gpu=pci.device_id,driver_version,name",
             "--format=csv,noheader"], text=True, timeout=15).strip()
        require(driver == manifest["driver"], "GPU/driver differs from prior native cache manifest")
        binaries = manifest["binaries"]
        for name in ("dxgi.dll", "d3d12.dll", "d3d12core.dll"):
            require(name in binaries, "missing backend identity: " + name)
        for name, digest in binaries.items():
            if name == "pipeline-probe.exe":
                continue
            require(Path(name).name == name, "invalid manifest binary name")
            directory = "dxvk" if name == "dxgi.dll" else "vkd3d-proton"
            path = a.proton / "files/lib/wine" / directory / "x86_64-windows" / name
            require(sha(path) == digest, "backend changed: " + name)
        report["backend_manifest_matched"] = True
        report["proton_version"] = (a.proton / "version").read_text().strip()
        require(os.access(a.proton / "proton", os.X_OK), "Proton launcher not executable")
        cache_root = prefix / SOURCE_CACHE.parent
        archive = scarlett_requests(a.executable.resolve(), cache_root)
        require(archive is not None and archive.is_dir(), "prepared request archive unavailable")
        requests = []
        for path in archive.iterdir():
            if path.suffix in REQUEST_PATTERNS and re.fullmatch(REQUEST_PATTERNS[path.suffix], path.stem):
                require(path.is_file() and not path.is_symlink(), "invalid archive entry")
                requests.append(path.stem)
        require(len(requests) == len(set(requests)) and len(requests) >= a.minimum_total,
                "request archive count or uniqueness mismatch")
        report["archived_requests"] = len(requests)
        compilers = {
            "wormhole": engine / "build/shader-compiler/x86_64-unknown-linux-gnu/release/xshader",
            "reference": a.reference_compiler,
        }
        original = os.environ.get("TUXBOX_XSHADER")
        try:
            for name, path in compilers.items():
                row = {}
                report["compilers"][name] = row
                try:
                    path = path.resolve(strict=True)
                    require(path.is_file() and os.access(path, os.X_OK), "compiler not executable")
                    os.environ["TUXBOX_XSHADER"] = str(path)
                    with tempfile.TemporaryDirectory(dir=out) as temp:
                        t = Path(temp)
                        tools, namespace = snapshot_compiler_cache(t / "xshader", t / "cache")
                        fingerprint = namespace.name
                        row["compiler_sha256"] = sha(path)
                        row["tool_hashes"] = {label: sha(Path(tool)) for label, tool in zip(("xshader","dxc","dxv"), tools)}
                    require(re.fullmatch(r"[a-f0-9]{64}", fingerprint), "invalid fingerprint")
                    row["fingerprint"] = fingerprint
                    row["matches_prior_fingerprint"] = fingerprint == a.expected_fingerprint
                    row.update(cache_counts(cache_root / "runtime" / fingerprint, requests))
                    row["coverage_floor_met"] = (
                        row["ready"] >= a.minimum_ready and
                        row["ready"] + row["refused"] >= a.minimum_total and
                        row["pending"] <= a.maximum_pending
                    )
                except (OSError, ValueError, subprocess.SubprocessError) as error:
                    row["error"] = str(error)
                    row["coverage_floor_met"] = False
        finally:
            if original is None:
                os.environ.pop("TUXBOX_XSHADER", None)
            else:
                os.environ["TUXBOX_XSHADER"] = original
        preferred = report["compilers"]["wormhole"]
        reference = report["compilers"]["reference"]
        report["eligible_compilers"] = [
            name for name, row in report["compilers"].items()
            if row.get("coverage_floor_met") and row.get("matches_prior_fingerprint")
        ]
        report["next_action"] = (
            "wormhole_compiler_matches_prepared_cache" if "wormhole" in report["eligible_compilers"] else
            "reference_compiler_only_explicit_control" if "reference" in report["eligible_compilers"] else
            "stop_no_verified_warm_compiler_namespace"
        )
        report["passed"] = bool(report["eligible_compilers"])
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        report["errors"].append(str(error))
    (out / "preflight.json").write_text(json.dumps(report, indent=2)+"\n")
    print(json.dumps(report, indent=2))
    print("Receipts:", out)
    return int(not report["passed"])

if __name__ == "__main__":
    raise SystemExit(main())
