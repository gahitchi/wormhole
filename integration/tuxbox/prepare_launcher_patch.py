#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Produce a review candidate for reviewed exact Apache-2.0 TuxBox source blobs."""
import argparse
import hashlib
from pathlib import Path

BASE_BLOBS = {
    "3d927de8028f031018c8a7a59b060928b225ae37",
    "afa7ad76d117c2c6ea8d52bcf092ce701289f36a",
}
EDITS = [
  [
    "def compile_lock(cache, key, timeout=90):",
    "def compile_lock(cache, key, timeout=90, *, namespace=\".locks\"):"
  ],
  [
    "    directory = cache / \".locks\"\n    directory.mkdir(exist_ok=True)",
    "    if namespace not in (\".locks\", \".publication-locks\"):\n        raise ValueError(\"invalid shader lock namespace\")\n    directory = cache / namespace\n    directory.mkdir(exist_ok=True)"
  ],
  [
    "\ndef cache_snapshot(dest, checksum, stages):",
    "\ndef publish_shader_pair(cache, dest, checksum, output, stamp):\n    # A stride-table retry may publish under a different source key.\n    # Use a distinct namespace to avoid recursively acquiring source locks.\n    # All cooperating writers acquire this lock last; readers still verify\n    # the checksum and may miss during publication or after interruption.\n    with compile_lock(cache, dest.stem, namespace=\".publication-locks\"):\n        os.replace(output, dest)\n        os.replace(stamp, checksum)\n\n\ndef cache_snapshot(dest, checksum, stages):"
  ],
  [
    "        flags = []\n        if linked:",
    "        flags = []\n        stage_later = False\n        if linked:"
  ],
  [
    "            source_data = verified_input(source, source_hash)\n            cooked.write_bytes(source_data)\n            inputs = (cooked,)",
    "            source_data = verified_input(source, source_hash)\n            # Keep at most 64 KiB extra per worker through cache validation.\n            # Archive and large inputs keep their original staging lifetime.\n            stage_later = not remember and len(source_data) <= 64 * 1024\n            if not stage_later:\n                cooked.write_bytes(source_data)\n            inputs = (cooked,)"
  ],
  [
    "        del source_data\n        def reuse():",
    "        if not stage_later:\n            del source_data\n        def reuse():"
  ],
  [
    "        if reuse():\n            return False\n        with compile_lock(cache, key):",
    "        if reuse():\n            return False\n        if stage_later:\n            cooked.write_bytes(source_data)\n            del source_data\n        with compile_lock(cache, key):"
  ],
  [
    "            os.replace(output, dest)\n            os.replace(stamp, checksum)\n            if session is not None:",
    "            publish_shader_pair(cache, dest, checksum, output, stamp)\n            if session is not None:"
  ]
]

def prepare(raw):
    blob = hashlib.sha1(b"blob " + str(len(raw)).encode() + b"\0" + raw).hexdigest()
    if blob not in BASE_BLOBS:
        raise ValueError("unreviewed source blob: " + blob)
    source = raw.decode("utf-8")
    for before, after in EDITS:
        if source.count(before) != 1:
            raise ValueError("unexpected source anchor: " + repr(before[:80]))
        source = source.replace(before, after, 1)
    source = "# Modified by Wormhole: bounded warm-hit staging and destination publication locking.\n" + source
    compile(source, "runtime_shaders.py", "exec")
    return source.encode("utf-8")

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    if args.source.resolve() == args.output.resolve():
        parser.error("output must not replace the input")
    raw = args.source.read_bytes()
    candidate = prepare(raw)
    with args.output.open("xb") as stream:
        stream.write(candidate)
    print("prepared", args.output, "sha256", hashlib.sha256(candidate).hexdigest())

if __name__ == "__main__":
    main()
