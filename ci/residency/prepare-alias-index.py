#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Apply a bounded, exact-anchor source transform to the reconstructed 0010 candidate."""
import argparse
from pathlib import Path

OLD = "    for writer in writes.iter() {\n        if textures\n            .iter()\n            .any(|t| !Arc::ptr_eq(writer, t) && overlaps(&writer.range(), &t.range()))\n        {\n            report_alias(\"overlapping placed texture layouts in one GPU write batch\");\n            break;\n        }\n    }\n"
NEW = "    if pending::any_write_alias(textures, writes, |t| Arc::as_ptr(t), |t| t.range()) {\n        report_alias(\"overlapping placed texture layouts in one GPU write batch\");\n    }\n"
ADDITION = "\n// Wormhole: indexed alias diagnostic for large submission batches.\n// No change to ordering, residency, publication, or the warning predicate.\nimpl Overlaps {\n    fn try_from_ranges(ranges: impl ExactSizeIterator<Item = Range<u64>>) -> Option<Self> {\n        let mut sorted = Vec::new();\n        let mut reach = Vec::new();\n        sorted.try_reserve_exact(ranges.len()).ok()?;\n        reach.try_reserve_exact(ranges.len()).ok()?;\n        sorted.extend(ranges.enumerate().map(|(index, range)| (range, index)));\n        sorted.sort_unstable_by_key(|(range, _)| range.start);\n        let mut furthest = 0;\n        for (range, _) in &sorted {\n            furthest = furthest.max(range.end);\n            reach.push(furthest);\n        }\n        Some(Self { sorted, reach })\n    }\n}\n\n/// Is a written range overlapped by a different image in the batch?\n/// Index writers, not the much larger read population. The small-batch and\n/// allocation-failure paths preserve the original pairwise predicate.\npub(super) fn any_write_alias<T, K: Eq>(\n    textures: &[T],\n    writes: &[T],\n    identity: impl Fn(&T) -> K,\n    range: impl Fn(&T) -> Range<u64>,\n) -> bool {\n    let linear = || {\n        writes.iter().any(|writer| {\n            let w = range(writer);\n            textures.iter().any(|texture| {\n                let t = range(texture);\n                identity(writer) != identity(texture) && w.start < t.end && t.start < w.end\n            })\n        })\n    };\n    if textures.is_empty() || writes.is_empty() {\n        return false;\n    }\n    // Avoid index construction for the usual few-writer case.\n    if writes.len() <= 8 {\n        return linear();\n    }\n    let Some(index) = Overlaps::try_from_ranges(writes.iter().map(&range)) else {\n        return linear();\n    };\n    textures.iter().any(|texture| {\n        index.of(&range(texture)).any(|i| identity(texture) != identity(&writes[i]))\n    })\n}\n\n"
ANCHOR = '#[cfg(test)]\n#[path = "../../tests/device/placement/pending.rs"]\nmod tests;'


def replace_once(text, old, new):
    if text.count(old) != 1:
        raise ValueError(f"source anchor not unique: {old[:120]}")
    return text.replace(old, new, 1)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine", type=Path)
    args = parser.parse_args()
    root = args.engine / "runtime/d3d12/src/device"
    placement = root / "placement.rs"
    pending = root / "placement/pending.rs"
    p = placement.read_text()
    q = pending.read_text()
    if "back_attributed(" not in p or "Wormhole: indexed alias diagnostic" in q:
        raise ValueError("expected unmodified 0010 candidate")
    p = replace_once(p, OLD, NEW)
    q = replace_once(q, ANCHOR, ADDITION + ANCHOR)
    placement.write_text(p)
    pending.write_text(q)
    print("PASS: exact 0012 source transformation (two production files)")


if __name__ == "__main__":
    main()
