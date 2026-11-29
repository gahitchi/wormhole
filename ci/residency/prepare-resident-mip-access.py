#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""0014: restrict XMem read resolution to already-held mips."""
import argparse
from pathlib import Path
HELPER = "/// Bounding span of exactly the mips this pass will read. Source offsets\n/// are not assumed to be monotonic (Xbox chains are laid out small-first).\nfn mip_source_span(mut ranges: impl Iterator<Item = core::ops::Range<u64>>) -> Option<core::ops::Range<u64>> {\n    let first = ranges.next()?;\n    Some(ranges.fold(first, |span, range| span.start.min(range.start)..span.end.max(range.end)))\n}\n\n"
OLD_SPAN = "        let start = self.mips.iter().map(|mip| mip.source.start).min()?;\n        let end = self.mips.iter().map(|mip| mip.source.end).max()?;\n        Some(start..end)"
NEW_SPAN = "        mip_source_span(self.mips.iter().map(|mip| mip.source.clone()))"
OLD_RESOLVE = "        let span = self.mip_span();\n        let resolved = match span {"
NEW_RESOLVE = "        // Use the same residency snapshot for resolving and reading. Keep\n        // full-chain watches and profile ranges unchanged: a later mapping\n        // marks the texture noted and must see every newly held mip.\n        let held = self.residency.first() as usize;\n        let span = mip_source_span(self.mips.iter().skip(held).map(|mip| mip.source.clone()));\n        let resolved = match span {"
OLD_LOOP = "        let held = self.residency.first() as usize;\n        for (level, mip) in self.mips.iter().enumerate().skip(held) {"
NEW_LOOP = "        for (level, mip) in self.mips.iter().enumerate().skip(held) {"
FIXTURE = "\n\n// Wormhole 0014: use actual reserved-resource residency and fake XMem\n// acquisitions; prove skipped mips do not expand the requested guest span.\n#[test]\n#[ignore = \"requires RTX 4050 laptop hardware and Wine/vkd3d\"]\nfn wormhole_resident_mip_access_rtx4050() {\n    use crate::device::placement::{budget::Room, gpu_writes, lock, upload::ByteSpares};\n    use super::{Digest, Scratch};\n    use crate::device::heap::backing;\n    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory4};\n\n    let setup = Setup::new(&chain(), 1).expect(\"hardware adapter required\");\n    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory1() }.unwrap();\n    let adapter: IDXGIAdapter1 = unsafe { factory.EnumAdapterByLuid(setup.device.GetAdapterLuid()) }.unwrap();\n    let adapter_desc = unsafe { adapter.GetDesc1() }.unwrap();\n    assert_eq!((adapter_desc.VendorId, adapter_desc.DeviceId), (0x10de, 0x28e1));\n    let texture = &setup.textures[0];\n    assert!(matches!(texture.residency.place(), crate::device::placement::residency::Place::Unbacked(_)));\n    TEST_EXPORTS.set(Some(Exports::with_access(fake_acquire, fake_acquire_runs, fake_access, fake_release)));\n\n    let mut room = Room(None);\n    assert!(texture.residency.map(&setup.device, &setup.transfer.queue, &texture.native, texture.desc.Flags, 2, &mut room).unwrap());\n    let first = texture.residency.first() as usize;\n    assert!(first > 0 && first < texture.mips.len());\n    let mut scratch = Scratch::default();\n    let mut spares = ByteSpares::default();\n    let mut changes = Vec::new();\n    let page_span = |skip: usize| {\n        let start = texture.mips.iter().skip(skip).map(|m| m.source.start).min().unwrap() + texture.address;\n        let end = texture.mips.iter().skip(skip).map(|m| m.source.end).max().unwrap() + texture.address;\n        let base = start & !(PAGE - 1);\n        (base, end.next_multiple_of(PAGE) - base)\n    };\n    let expected_partial = page_span(first);\n    let expected_full = page_span(0);\n    assert!(expected_partial.1 < expected_full.1, \"fixture must omit whole pages\");\n    for skip in [first, 0] {\n        if skip == 0 {\n            assert!(texture.residency.map(&setup.device, &setup.transfer.queue, &texture.native, texture.desc.Flags, 0, &mut room).unwrap());\n            assert_eq!(texture.residency.first(), 0);\n        }\n        let mut tally = Tally::on();\n        let acquired = ACQUIRED.load(Ordering::Acquire);\n        LAST_ACCESS_START.store(0, Ordering::Release);\n        LAST_ACCESS_BYTES.store(0, Ordering::Release);\n        texture.changed(&mut changes, &mut scratch, &mut spares, gpu_writes::begin(), &mut tally).unwrap();\n        assert_eq!(ACQUIRED.load(Ordering::Acquire) - acquired, 1, \"one resolved guest span\");\n        assert_eq!((LAST_ACCESS_START.load(Ordering::Acquire), LAST_ACCESS_BYTES.load(Ordering::Acquire)), page_span(skip));\n        let want: Vec<_> = if skip == first { (first..texture.mips.len()).collect() } else { (0..first).collect() };\n        assert_eq!(changes.iter().map(|c| c.level).collect::<Vec<_>>(), want);\n        for c in &changes {\n            let mip = &texture.mips[c.level];\n            let mut expected = vec![0; (mip.source.end - mip.source.start) as usize];\n            backing::read_guest(texture.address + mip.source.start, &mut expected).expect(\"guest read\");\n            assert_eq!(c.bytes, expected);\n            assert_eq!(c.digest, Digest::of(&expected));\n            // Model the completed snapshot baseline. This test verifies\n            // access and native mappings, not GPU pixel output.\n            lock(&texture.contents).previous[c.level] = Some(c.digest);\n        }\n        changes.clear();\n    }\n    let done: ID3D12Fence = unsafe { setup.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.unwrap();\n    unsafe {\n        setup.transfer.queue.Signal(&done, 1).unwrap();\n        done.SetEventOnCompletion(1, Default::default()).unwrap();\n    }\n    println!(\"WORMHOLE_RESIDENT_MIP_ACCESS PASS pci=10de:28e1 first={first} partial_bytes={} full_bytes={} exact_snapshots=1 growth=1\", expected_partial.1, expected_full.1);\n}\n"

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
    if "wormhole_first_snapshot_rtx4050" not in tests or "fn mip_source_span(" in source:
        raise ValueError("expected 0013B")
    anchor = "struct Check<'a> {"
    # Place helper before the documentation of Check, not between docs and struct.
    anchor = "/// A check that has not yet found every mip as it was uploaded."
    source = once(source, anchor, HELPER + anchor)
    source = once(source, OLD_SPAN, NEW_SPAN)
    source = once(source, OLD_RESOLVE, NEW_RESOLVE)
    source = once(source, OLD_LOOP, NEW_LOOP)
    anchor = "static ACQUIRED: AtomicU64 = AtomicU64::new(0);"
    tests = once(tests, anchor, anchor + "\nstatic LAST_ACCESS_START: AtomicU64 = AtomicU64::new(0);\nstatic LAST_ACCESS_BYTES: AtomicU64 = AtomicU64::new(0);")
    anchor = 'unsafe extern "system" fn fake_access(address: u64, bytes: u64, output: *mut BackingRun, count: *mut u32, hold: *mut u64) -> i32 {'
    tests = once(tests, anchor, anchor + "\n    LAST_ACCESS_START.store(address, Ordering::Release);\n    LAST_ACCESS_BYTES.store(bytes, Ordering::Release);")
    p.write_text(source)
    t.write_text(tests + FIXTURE)
    print("PASS: 0014 held-mip read scope and strict hardware fixture")

if __name__ == "__main__":
    main()
