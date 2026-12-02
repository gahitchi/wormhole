#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Stage the V07 texture-only fix in an isolated worktree, without launching.

No network, no source-checkout changes, no commits, no game access.
The caller must have fetched the exact published source commit already.
"""
import argparse
import hashlib
import json
import pathlib
import subprocess
import sys

SOURCE = "f817161cd0317ee7b011490b7a6bddaadd11ebdd"
PARENT = "86a97ef69f38dcfbec14d310b74b3c16b2e543a3"
CHECKPOINT = "aa1a4d6"
SOURCE_PATHS = (
    "crates/wormhole-vulkan/fixtures/xbox-native-provider.c",
    "crates/wormhole-vulkan/src/bin/native-host.rs",
    "crates/wormhole-vulkan/src/persistent.rs",
    "crates/wormhole-vulkan/src/provider.rs",
)

def git(repo, *args, check=True, data=None):
    return subprocess.run(
        ["git", "-C", str(repo), *args], input=data, capture_output=True, check=check
    )

def resolve(repo, rev):
    return git(repo, "rev-parse", "--verify", rev + "^{commit}").stdout.decode().strip()

def paths(data):
    return sorted(p.decode() for p in data.split(b"\0") if p)

def stage(repo, out, checkpoint=CHECKPOINT, source=SOURCE, parent=PARENT):
    # Source/parent overrides are used only by independent unit controls.
    root = pathlib.Path(git(repo, "rev-parse", "--show-toplevel").stdout.decode().strip()).resolve()
    out = pathlib.Path(out).resolve()
    common = pathlib.Path(git(root, "rev-parse", "--path-format=absolute", "--git-common-dir").stdout.decode().strip()).resolve()
    if out == root or root in out.parents or out == common or common in out.parents:
        raise ValueError("output must be outside the source checkout and Git directory")
    if out.exists():
        raise ValueError("output must not already exist")
    original_head = resolve(root, "HEAD")
    original_status = git(root, "status", "--porcelain=v1", "--untracked-files=no").stdout
    if original_status:
        raise ValueError("source checkout has tracked modifications; preserve them first")
    local = resolve(root, checkpoint)
    if original_head != local:
        raise ValueError("source checkout HEAD does not match the explicit local checkpoint")
    resolved_source = resolve(root, source)
    resolved_parent = resolve(root, parent)
    actual_parents = git(root, "rev-list", "--parents", "-n", "1", resolved_source).stdout.decode().split()
    if actual_parents != [resolved_source, resolved_parent]:
        raise ValueError("texture source does not have the expected sole parent")
    patch = git(root, "diff", "--binary", "--full-index", "--no-ext-diff",
                resolved_parent, resolved_source, "--", *SOURCE_PATHS).stdout
    expected = sorted(SOURCE_PATHS)
    changed = paths(git(root, "diff", "--name-only", "-z", resolved_parent,
                        resolved_source, "--", *SOURCE_PATHS).stdout)
    if not patch or changed != expected:
        raise ValueError("texture source patch does not contain exactly the expected four paths")
    out.mkdir(parents=False)
    worktree = out / "worktree"
    patch_file = out / "texture-only.patch"
    patch_file.write_bytes(patch)
    receipt = {
        "format": "wormhole-v07-texture-stage-v1",
        "checkpoint": local,
        "source": resolved_source,
        "parent": resolved_parent,
        "patch_sha256": hashlib.sha256(patch).hexdigest(),
        "paths": expected,
        "worktree": str(worktree),
        "status": "not_staged",
        "launch_performed": False,
        "hardware_qualified": False,
    }
    try:
        git(root, "worktree", "add", "--detach", str(worktree), local)
        result = git(worktree, "apply", "--3way", "--index", "--whitespace=nowarn", "-",
                     data=patch, check=False)
        (out / "apply.log").write_bytes(result.stdout + result.stderr)
        unmerged = paths(git(worktree, "diff", "--name-only", "--diff-filter=U", "-z").stdout)
        staged = paths(git(worktree, "diff", "--cached", "--name-only", "-z").stdout)
        receipt["unmerged"] = unmerged
        receipt["staged"] = staged
        if result.returncode or unmerged:
            receipt["status"] = "conflict_or_apply_failure"
        elif not staged or not set(staged).issubset(expected):
            receipt["status"] = "unexpected_staged_paths"
        elif git(worktree, "diff", "--quiet", check=False).returncode:
            receipt["status"] = "unstaged_changes"
        elif git(worktree, "diff", "--cached", "--check", check=False).returncode:
            receipt["status"] = "diff_check_failed"
        else:
            receipt["status"] = "staged_for_review"
    finally:
        receipt["source_head_unchanged"] = resolve(root, "HEAD") == original_head
        receipt["source_status_unchanged"] = git(root, "status", "--porcelain=v1", "--untracked-files=no").stdout == original_status
        if not receipt["source_head_unchanged"] or not receipt["source_status_unchanged"]:
            receipt["status"] = "source_checkout_changed"
        (out / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
    return receipt

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=pathlib.Path, required=True)
    parser.add_argument("--out", type=pathlib.Path, required=True)
    parser.add_argument("--checkpoint", default=CHECKPOINT)
    a = parser.parse_args()
    try:
        receipt = stage(a.repo, a.out, checkpoint=a.checkpoint)
    except (ValueError, OSError, subprocess.CalledProcessError) as exc:
        print("V07 TEXTURE STAGE STOP: " + str(exc), file=sys.stderr)
        return 2
    print(json.dumps(receipt, indent=2))
    if receipt["status"] != "staged_for_review":
        return 2
    print("V07 TEXTURE STAGE PASS isolated=1 launch=0")
    return 0

if __name__ == "__main__":
    raise SystemExit(main())
