#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""0013B: remove redundant fresh-mip hash and fallback snapshot copy."""
import argparse
from pathlib import Path
OLD = "                let begin = tally.begin();\n                let digest = digest_runs(runs, address, size);\n                tally.add(begin, Step::Digest, 1, size as u64);\n                if let Some(digest) = digest {\n                    tally.note(Count::InPlace, 1, size as u64);\n                    if contents.previous[level] == Some(digest) {\n                        continue;\n                    }\n"
NEW = "                // A mip without a previous digest must upload even if it is\n                // all zero. Hash the owned snapshot, not the guest twice.\n                let first = contents.previous[level].is_none();\n                let readable = if let Some(previous) = contents.previous[level] {\n                    let begin = tally.begin();\n                    let digest = digest_runs(runs, address, size);\n                    tally.add(begin, Step::Digest, 1, size as u64);\n                    if let Some(digest) = digest {\n                        tally.note(Count::InPlace, 1, size as u64);\n                        if digest == previous {\n                            continue;\n                        }\n                        true\n                    } else {\n                        false\n                    }\n                } else {\n                    true\n                };\n                if readable {\n"
COPY_ANCHOR = "                    if copied {\n                        // The title may have written the mip since it was"
COPY_NEW = "                    if copied {\n                        if first {\n                            tally.note(Count::InPlace, 1, size as u64);\n                        }\n                        // The title may have written the mip since it was"
FALLBACK_ANCHOR = "            tally.note(fallback, 1, size as u64);\n            let begin = tally.begin();"
FALLBACK_NEW = "            tally.note(fallback, 1, size as u64);\n            // Without a baseline there is no possibility of skipping the\n            // upload after a successful read. Read directly into its owned\n            // buffer rather than keeping a second full mip in scratch.\n            if contents.previous[level].is_none() {\n                let mut owned = spares.take(size)?;\n                let begin = tally.begin();\n                let read = self.read_mip(mip, &mut owned, tally)?;\n                tally.add(begin, Step::Read, 1, if read.is_some() { size as u64 } else { 0 });\n                if let Some(bytes) = read {\n                    let begin = tally.begin();\n                    let digest = Digest::of(bytes);\n                    tally.add(begin, Step::Digest, 1, bytes.len() as u64);\n                    changes.push(upload::Change { texture: self.clone(), level, bytes: owned, digest });\n                } else {\n                    all_read = false;\n                    contents.previous[level] = None;\n                    spares.put(owned);\n                }\n                continue;\n            }\n            let begin = tally.begin();"
FIXTURE = "\n\n// Wormhole 0013B: execute actual Texture::changed against the fake XMem\n// split-run source and the guarded fallback, on the required hardware.\n// No actual game, no skip, no dummy content or weakened hash comparison.\n#[test]\n#[ignore = \"requires RTX 4050 laptop hardware and Wine/vkd3d\"]\nfn wormhole_first_snapshot_rtx4050() {\n    use crate::device::placement::{gpu_writes, lock, upload::ByteSpares};\n    use super::{Digest, Scratch};\n    use crate::device::heap::backing;\n    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory4};\n\n    let setup = Setup::new(&chain(), 2).expect(\"hardware adapter required\");\n    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory1() }.unwrap();\n    let adapter: IDXGIAdapter1 = unsafe { factory.EnumAdapterByLuid(setup.device.GetAdapterLuid()) }.unwrap();\n    let desc = unsafe { adapter.GetDesc1() }.unwrap();\n    assert_eq!((desc.VendorId, desc.DeviceId), (0x10de, 0x28e1), \"RTX 4050 laptop required\");\n\n    // Force one fresh texture through fallback, leave the other on the\n    // resolved-run path. Both must produce exactly the bytes from guest.\n    for (index, texture) in setup.textures.iter().enumerate() {\n        let fallback = index == 1;\n        lock(&texture.contents).faulted = fallback;\n        let mut scratch = Scratch::default();\n        let mut spares = ByteSpares::default();\n        let mut changes = Vec::new();\n        let mut tally = Tally::on();\n        let mips = texture.mips.len() as u64;\n        texture.changed(&mut changes, &mut scratch, &mut spares, gpu_writes::begin(), &mut tally).unwrap();\n        assert_eq!(changes.len() as u64, mips);\n        assert_eq!(tally.units(Step::Digest).0, mips, \"one hash per fresh mip\");\n        assert_eq!(tally.units(Step::Read).0, mips, \"one snapshot per fresh mip\");\n        assert_eq!(scratch.copy.capacity(), 0, \"fresh fallback does not retain scratch\");\n        for (i, change) in changes.iter().enumerate() {\n            assert_eq!(change.level, i);\n            let mip = &texture.mips[change.level];\n            let mut expected = vec![0; (mip.source.end - mip.source.start) as usize];\n            backing::read_guest(texture.address + mip.source.start, &mut expected).expect(\"guest read\");\n            assert_eq!(change.bytes, expected, \"mip {i}\");\n            assert_eq!(change.digest, Digest::of(&expected), \"mip {i}\");\n            lock(&texture.contents).previous[i] = Some(change.digest);\n        }\n        // Model the completed snapshot baseline (the test intentionally\n        // does not submit GPU uploads). A stable subsequent check queues none.\n        changes.clear();\n        let mut again = Tally::on();\n        texture.changed(&mut changes, &mut scratch, &mut spares, gpu_writes::begin(), &mut again).unwrap();\n        assert!(changes.is_empty());\n        assert_eq!(again.units(Step::Read).0, 0, \"unchanged resolved bytes not copied\");\n    }\n    println!(\"WORMHOLE_FIRST_SNAPSHOT PASS pci=10de:28e1 resolved=1 fallback=1 exact_bytes=1 one_digest_per_mip=1 no_scratch=1\");\n}\n"

def once(text, anchor, replacement):
    if text.count(anchor) != 1:
        raise ValueError(f"source anchor not unique: {anchor[:100]}")
    return text.replace(anchor, replacement, 1)

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine", type=Path)
    args = parser.parse_args()
    root = args.engine / "runtime/d3d12/src"
    p = root / "device/placement/guest_read.rs"
    t = root / "tests/device/placement/guest_read.rs"
    source, tests = p.read_text(), t.read_text()
    if "WORMHOLE_DEFER_UNUSED_BACKING" not in (root / "device/placement.rs").read_text():
        raise ValueError("0013A candidate required")
    if "wormhole_first_snapshot_rtx4050" in tests:
        raise ValueError("already transformed")
    source = once(source, OLD, NEW)
    source = once(source, COPY_ANCHOR, COPY_NEW)
    source = once(source, FALLBACK_ANCHOR, FALLBACK_NEW)
    p.write_text(source)
    t.write_text(tests + FIXTURE)
    print("PASS: 0013B first snapshot transformation; strict hardware fixture added")

if __name__ == "__main__":
    main()
