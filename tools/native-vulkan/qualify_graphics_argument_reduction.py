#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Qualify exact locally retained shader modules with the native engine.
No shader publication, modified shader export, GPU submission or admission.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

RESULT = re.compile(
    r"V07 GRAPHICS_ARGUMENT_MODULE PASS before=([0-9a-f]{9}) after=([0-9a-f]{9}) "
    r"words_before=(\d+) words_after=(\d+) conservative_before=([01]) conservative_after=([01])"
)

def require(condition, reason):
    if not condition:
        raise RuntimeError(reason)

def bounded(path, limit):
    require(path.is_file() and not path.is_symlink() and 0 < path.stat().st_size <= limit,
            "invalid input extent")
    with path.open("rb") as stream:
        raw = stream.read(limit + 1)
    require(0 < len(raw) <= limit, "input changed during read")
    return raw

def digest(raw):
    return hashlib.sha256(raw).hexdigest()

def qualify(host, stage, source, normalize=False):
    require(stage in ("vs", "ps"), "invalid stage")
    env = dict(os.environ)
    env.pop("WORMHOLE_NATIVE_GRAPHICS_ARGUMENT_NORMALIZE", None)
    if normalize:
        env["WORMHOLE_NATIVE_GRAPHICS_ARGUMENT_NORMALIZE"] = "1"
    p = subprocess.run([str(host), "--graphics-argument-module", stage, str(source)],
                       env=env, capture_output=True, text=True, timeout=150)
    require(p.returncode == 0, "native module qualification failed")
    rows = [RESULT.fullmatch(line) for line in p.stdout.splitlines()]
    rows = [row for row in rows if row]
    require(len(rows) == 1, "missing or ambiguous native module receipt")
    before, after = (int(rows[0][i], 16) for i in (1, 2))
    nw, mw, cb, ca = (int(rows[0][i]) for i in (3, 4, 5, 6))
    require(before < 1 << 36 and not after & ~before and 5 <= mw <= 262144 and
            5 <= nw <= 262144 and (normalize or mw <= nw),
            "inconsistent native reduction receipt")
    return dict(before_mask=before, after_mask=after,
                before_words=before.bit_count(), after_words=after.bit_count(),
                original_spirv_words=nw, reduced_spirv_words=mw,
                conservative_before=bool(cb), conservative_after=bool(ca))

def self_test(host):
    # Numeric IDs exceed all ordinary literals, so this is not dependent on
    # a GLSL compiler's optimizer or on accidental literal/ID collisions.
    fixture = """OpCapability Shader
OpMemoryModel Logical GLSL450
OpEntryPoint Fragment %100 "main" %101 %102
OpExecutionMode %100 OriginUpperLeft
OpDecorate %102 Location 0
OpDecorate %113 ArrayStride 4
OpDecorate %114 Block
OpMemberDecorate %114 0 Offset 0
%110 = OpTypeVoid
%111 = OpTypeInt 32 0
%112 = OpConstant %111 32
%113 = OpTypeArray %111 %112
%114 = OpTypeStruct %113
%115 = OpTypePointer PushConstant %114
%116 = OpTypePointer PushConstant %111
%117 = OpTypePointer Function %111
%118 = OpTypePointer Output %111
%119 = OpTypeFunction %110
%120 = OpTypeBool
%121 = OpConstantTrue %120
%122 = OpConstant %111 0
%123 = OpConstant %111 7
%124 = OpConstant %111 8
%101 = OpVariable %115 PushConstant
%102 = OpVariable %118 Output
%100 = OpFunction %110 None %119
%130 = OpLabel
%131 = OpVariable %117 Function
%132 = OpAccessChain %116 %101 %122 %123
%133 = OpLoad %111 %132
OpStore %131 %133
%134 = OpAccessChain %116 %101 %122 %124
OpSelectionMerge %140 None
OpBranchConditional %121 %135 %137
%135 = OpLabel
%136 = OpLoad %111 %134
OpStore %131 %136
OpBranch %140
%137 = OpLabel
%138 = OpLoad %111 %134
OpStore %131 %138
OpBranch %140
%140 = OpLabel
%141 = OpLoad %111 %131
OpStore %102 %141
OpReturn
OpFunctionEnd
"""
    with tempfile.TemporaryDirectory(prefix="wh-argument-reduction-") as tmp:
        tmp = Path(tmp)
        for bypass in (False, True):
            asm = tmp / "control.spvasm"
            spv = tmp / "control.spv"
            asm.write_text(fixture.replace("OpStore %131 %138\n", "") if bypass else fixture)
            subprocess.run(["spirv-as", "--target-env", "vulkan1.3", "--preserve-numeric-ids",
                            str(asm), "-o", str(spv)], check=True, timeout=30)
            result = qualify(host, "ps", spv)
            require(result["before_mask"] == (1 << 7) | (1 << 8), "binary input read mask")
            expected = (1 << 7) | (1 << 8) if bypass else 1 << 8
            require(result["after_mask"] == expected, "binary output read mask")
            if not bypass:
                require(result["reduced_spirv_words"] < result["original_spirv_words"],
                        "binary reduction did not remove code")
                normalized = qualify(host, "ps", spv, normalize=True)
                require(normalized["after_mask"] == 1 << 8, "host normalization read mask")
    print("V07 ARGUMENT_REDUCTION_BINARY PASS branches=2 bypass=1 validated=2")

def corpus(host, family, evidence_path, out, optimizer=False, normalize=False):
    family = family.resolve(strict=True)
    evidence_bytes = bounded(evidence_path, 16 * 1024 * 1024)
    evidence = json.loads(evidence_bytes)
    require(evidence.get("scope") == "offline_graphics_argument_evidence" and
            evidence.get("runtime_admitted") is False, "unexpected evidence scope")
    expected = {}
    for entry in evidence["entries"]:
        for attempt in entry["attempts"]:
            sha = attempt["module_sha256"]
            require(re.fullmatch(r"[a-f0-9]{64}", sha) is not None, "invalid module digest")
            require(expected.setdefault(sha, entry["role"]) == entry["role"], "stage identity conflict")
    require(0 < len(expected) <= 256, "module coverage bound")
    root = (family / "corpus").resolve(strict=True)
    manifest_bytes = bounded(root / "candidates" / "manifest.json", 16 * 1024 * 1024)
    manifest = json.loads(manifest_bytes)
    require(manifest.get("runtime_admitted") is False, "unexpected manifest admission state")
    records, seen = [], set()
    if optimizer:
        import graphics_argument_optimizer as opt
        profiles, optimizer_version = opt.available_profiles()
    for row in manifest["modules"]:
        sha = row["module_sha256"]
        if sha not in expected or sha in seen:
            continue
        rel = Path(row["path"])
        require(not rel.is_absolute() and ".." not in rel.parts and rel.parts and
                rel.parts[0] == "candidates", "invalid private module path")
        source = root / rel
        require(source.resolve(strict=True).is_relative_to(root / "candidates"), "module path escape")
        raw = bounded(source, 1048576)
        require(digest(raw) == sha and row["role"] == expected[sha], "exact module identity mismatch")
        seen.add(sha)
        record = dict(module_sha256=sha, role=row["role"], container_sha256=row["container_sha256"])
        try:
            # Analyze a private immutable copy, not a mutable manifest path.
            with tempfile.TemporaryDirectory(prefix="wh-argument-module-") as tmp:
                local = Path(tmp) / "module.spv"
                local.write_bytes(raw)
                record.update(qualify(host, row["role"], local, normalize=normalize), validated=True)
                if optimizer:
                    record["optimizer"] = opt.analyze(host, row["role"], local, profiles, qualify)
        except (RuntimeError, subprocess.TimeoutExpired, OSError) as exc:
            record.update(validated=False, failure=type(exc).__name__ + ": " + str(exc).splitlines()[0][:200])
        records.append(record)
    require(seen == set(expected), "incomplete manifest coverage")
    good = [r for r in records if r["validated"]]
    report = dict(scope="private_exact_graphics_argument_reduction",
                  evidence_sha256=digest(evidence_bytes), manifest_sha256=digest(manifest_bytes),
                  host_sha256=digest(bounded(host, 256 * 1024 * 1024)),
                  modules=len(records), validated=len(good),
                  narrowed=sum(r["after_words"] < r["before_words"] for r in good),
                  removed_argument_reads=sum(r["before_words"] - r["after_words"] for r in good),
                  runtime_admitted=False, semantic_equivalence_verified=False,
                  gameplay_verified=False, records=records)
    if normalize:
        report["scope"] = "private_host_graphics_argument_normalization"
    if optimizer:
        report["scope"] = "private_exact_graphics_argument_optimizer_matrix"
        report["optimizer_version"] = optimizer_version
        report["profiles"] = profiles
        report["profile_totals"] = opt.summarize(good, profiles)
    with out.open("x") as stream:
        json.dump(report, stream, indent=2)
        stream.write("\n")
    print(json.dumps({k:v for k,v in report.items() if k != "records"}, indent=2))
    print("RECEIPT=" + str(out))
    return 0 if len(good) == len(records) else 1

def main():
    os.umask(0o077)
    lab = Path.home() / "leonida-lab"
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--host", type=Path, required=True)
    p.add_argument("--family", type=Path, default=lab / "raster-family-20261205-003003")
    p.add_argument("--evidence", type=Path, default=lab / "graphics-arguments-20261205-004755.json")
    p.add_argument("--out", type=Path, default=Path.home() / "Downloads" / "wormhole-argument-reduction.json")
    p.add_argument("--self-test", action="store_true")
    p.add_argument("--optimizer-matrix", action="store_true",
                   help="test independent normalization profiles; never admit transformed modules")
    p.add_argument("--host-normalize", action="store_true",
                   help="qualify opt-in native host -O transformation")
    args = p.parse_args()
    host = args.host.resolve(strict=True)
    if args.self_test:
        self_test(host)
        return 0
    require(not (args.optimizer_matrix and args.host_normalize), "choose one qualification mode")
    return corpus(host, args.family, args.evidence, args.out, args.optimizer_matrix, args.host_normalize)

if __name__ == "__main__":
    raise SystemExit(main())
