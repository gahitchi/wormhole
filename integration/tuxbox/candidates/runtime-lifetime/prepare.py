#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Prepare the exact independent V07 runtime contract source candidate.

No game input, SDK download, provider installation, or title launch occurs.
A successful preparation receipt is NOT runtime/ABI or service acceptance.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile

UPSTREAM = "https://github.com/brcly/TuxBox.git"
REVISION = "11a278a993652c6d0b39399531282d10705daddc"
HERE = Path(__file__).resolve().parent
REPO = HERE.parents[3]
BASE = {
    "runtime/xgameruntime/src/lib.rs": "171d3faa46f1400146c6fd9bbd460f5c82b6d18e",
    "runtime/xgameruntime/src/services.rs": "e94635ae64e6e150380a0857632c0bff12d412a5",
    "runtime/xgameruntime/src/queue.rs": "91fce485f8db4987d1c9b132c9bed06e917372db",
    "runtime/xgameruntime/src/probe.rs": "144dc043f8018e55ec2662b7e2e8153c0b933cc2",
    "runtime/xgameruntime/Cargo.toml": "8d346f101d46402b50012bb34178d05f697cb905",
}
PATCHES = (
    ("0001-checked-lifetime.patch", "641b805413aa57da638544d48897fea65e16afa3"),
    ("0002-async-storage-contracts.patch", "ec496908b62d7f70fbd9a60ede654774004b3b2a"),
    ("0003-canceled-work.patch", "5fd273d62e94276dd9e3eb5525995d3e1476a51b"),
    ("0004-queue-boundaries.patch", "f564ec0a969c952df37ce23dab6d0eaace7d75ac"),
    ("0005-completion-drain.patch", "6f04c1ec370039074ddd2266402bfe9a0230e866"),
    ("0006-accepted-queue-ownership.patch", "69130b0a0aa34958d0919982ea32063dfefde977"),
    ("0007-callback-pending.patch", "8baea7151c8fe843a98ab84e56ce4a671f13b6ff"),
    ("0008-network-hint.patch", "2c362d2d4f1c7a3c74e261f29519af95a967ea9c"),
    ("0009-package-boundary.patch", "ea5b20130a50848342343f2ee8df7dd56dad0181"),
    ("0010-local-link-observation.patch", "87e249881b5c4fd91d7b91b90f60753153aa68da"),
)
INTERMEDIATE = {
    "runtime/xgameruntime/src/lib.rs": "9202c205a9acb465f8a80d262c216a5454ee5612",
    "runtime/xgameruntime/src/services.rs": "04a64d832f933d26030728cf952c96f609b41382",
}

# Matching final blobs observed on both Windows and Linux in run 46828132124.
FINAL = {
    "runtime/xgameruntime/Cargo.toml": "a9d9521aefa292b978ccc42291dc4df431422c63",
    "runtime/xgameruntime/src/lib.rs": "9202c205a9acb465f8a80d262c216a5454ee5612",
    "runtime/xgameruntime/src/probe.rs": "5a02631b426f8d4de8f887098d866a4c5f43229b",
    "runtime/xgameruntime/src/queue.rs": "43f9f8584f89e7de9f3e1d9c30b56396da852c82",
    "runtime/xgameruntime/src/services.rs": "77432fde4ea0091eba1dba39dabcdf37f1ae469e",
}


def git(root, *args, data=None):
    return subprocess.run(
        ["git", "-C", str(root), *args], input=data, stdout=subprocess.PIPE,
        check=True, timeout=180,
    ).stdout


def blob(data):
    return hashlib.sha1(b"blob " + str(len(data)).encode("ascii") + b"\0" + data,
                        usedforsecurity=False).hexdigest()


def verify_files(root, expected):
    for name, digest in expected.items():
        if blob((root / name).read_bytes()) != digest:
            raise ValueError(f"source identity mismatch: {name}")


def prepare(out, local_source=None):
    out = Path(out).absolute()
    if out.exists() or out.is_symlink():
        raise FileExistsError(f"output already exists: {out}")
    if not out.parent.is_dir():
        raise ValueError("output parent must exist")
    source = UPSTREAM
    if local_source is not None:
        source = str(Path(local_source).resolve(strict=True))
        git(source, "rev-parse", "--verify", REVISION + "^{commit}")
    revision = git(REPO, "rev-parse", "HEAD").decode("ascii").strip()
    # Read committed bytes even when checkout uses CRLF conversion.
    patches = []
    for name, expected in PATCHES:
        path = (HERE / name).relative_to(REPO).as_posix()
        data = git(REPO, "cat-file", "blob", f"{revision}:{path}")
        if blob(data) != expected:
            raise ValueError(f"patch identity mismatch: {name}")
        patches.append((name, expected, data))

    with tempfile.TemporaryDirectory(prefix=".v07-runtime-", dir=out.parent) as tmp:
        root = Path(tmp) / "source"
        root.mkdir()
        git(root, "init", "-q")
        git(root, "config", "core.autocrlf", "false")
        git(root, "fetch", "--no-tags", "--depth=1", "--", source, REVISION)
        git(root, "checkout", "--detach", "FETCH_HEAD")
        if git(root, "rev-parse", "HEAD").decode("ascii").strip() != REVISION:
            raise ValueError("upstream revision mismatch")
        verify_files(root, BASE)
        applied = []
        for name, expected, data in patches:
            git(root, "apply", "--check", "-", data=data)
            git(root, "apply", "-", data=data)
            applied.append({"name": name, "git_blob": expected})
            if len(applied) == 2:
                verify_files(root, INTERMEDIATE)
        verify_files(root, FINAL)
        git(root, "diff", "--check")
        changed = git(root, "diff", "--name-only", "-z").decode("utf-8").split("\0")
        if set(filter(None, changed)) != set(BASE):
            raise ValueError("unexpected changed source inventory")
        receipt = {
            "scope": "independent_runtime_source_preparation",
            "wormhole_revision": revision,
            "upstream_revision": REVISION,
            "patches": applied,
            "source_blobs": {name: blob((root / name).read_bytes()) for name in BASE},
            "runtime_verified": False,
            "service_interoperability_verified": False,
            "title_execution_verified": False,
        }
        (root / "wormhole-runtime-preparation.json").write_text(
            json.dumps(receipt, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        if out.exists() or out.is_symlink():
            raise FileExistsError(f"output appeared during preparation: {out}")
        root.rename(out)
    return receipt


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--local-source", type=Path, help="existing TuxBox git checkout; never modified")
    args = parser.parse_args()
    try:
        receipt = prepare(args.out, args.local_source)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f"Preparation failed: {error}\n")
    print(json.dumps(receipt, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
