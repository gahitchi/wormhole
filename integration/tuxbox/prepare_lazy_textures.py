#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Prepare opt-in PR #378 port with ordered partial mapping retirement."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
from prepare_pipeline_admission import replace

PIN = "8fce45f0e7bfd96af7639f82e18322195e9f2903"
D = "runtime/d3d12/src/"
PLACEMENT = D + "device/placement.rs"
UPLOAD = D + "device/placement/upload.rs"
RESIDENCY = D + "device/placement/residency.rs"
TEST = D + "tests/device/placement/residency.rs"
BLOBS = {RESIDENCY: "36ac48fa90aa47ef4837bff149a4b4684b6e3fd4",
         TEST: "53fd0c08938d87573534e977ffccb2b75c3f79f8"}

def pinned(upstream, path):
    raw = subprocess.check_output(["git", "-C", str(upstream), "show", f"{PIN}:{path}"])
    header = f"blob {len(raw)}\0".encode()
    if hashlib.sha1(header + raw).hexdigest() != BLOBS[path]:
        raise ValueError("unexpected upstream blob identity")
    return raw.decode()

def prepare(engine, upstream):
    old = {p: (engine / p).read_text() for p in (PLACEMENT, UPLOAD)}
    for p in (RESIDENCY, TEST):
        if (engine / p).exists() or (engine / p).is_symlink():
            raise ValueError("lazy residency files already exist; do not overwrite")
        old[p] = None
    s = old[PLACEMENT]
    s = replace(s, "mod upload;", "mod residency;\nmod upload;")
    s = replace(s, "pub(crate) struct Texture {\n    pub(super) native: ID3D12Resource,",
                "pub(crate) struct Texture {\n    pub(super) native: ID3D12Resource,\n    residency: residency::Residency,")
    s = replace(s, '''        let native = committed(
            device,
            D3D12_HEAP_TYPE_DEFAULT,
            &host,
            D3D12_RESOURCE_STATE_COMMON,
            clear,
        )?;''',
                '''        // Port of upstream #378; packed casts and multi-plane images
        // retain the established committed allocation path.
        let reserved = if pitch.is_none() && !super::allocation::needs_packed_uav_cast(device, host.Format, host.Flags) {
            residency::reserve(device, &host, clear)
        } else {
            None
        };
        let (native, residency) = match reserved {
            Some(reserved) => reserved,
            None => (committed(
                device,
                D3D12_HEAP_TYPE_DEFAULT,
                &host,
                D3D12_RESOURCE_STATE_COMMON,
                clear,
            )?, residency::Residency::Committed),
        };''')
    s = replace(s, "        Ok(Arc::new(Self {\n            native,\n            desc: *desc,",
                "        Ok(Arc::new(Self {\n            native,\n            residency,\n            desc: *desc,")
    s = replace(s, "        submissions.transfer.refresh(device, &textures)",
                "        submissions.transfer.back(device, &textures)?;\n        submissions.transfer.refresh(device, &textures)")
    s = replace(s, "    transfer.refresh(&device.native, &refresh)?;",
                "    transfer.back(&device.native, textures)?;\n    transfer.refresh(&device.native, &refresh)?;")
    placement = s

    s = old[UPLOAD]
    s = replace(s, "pub(super) struct Transfer {\n    queue: ID3D12CommandQueue,",
                "pub(super) struct Transfer {\n    pub(super) queue: ID3D12CommandQueue,")
    s = replace(s, "    pending: VecDeque<(u64, Upload)>,",
                "    pending: VecDeque<(u64, Upload)>,\n    pub(super) pending_mappings: VecDeque<(u64, Vec<Arc<Texture>>)>,")
    s = replace(s, "            pending: VecDeque::new(),",
                "            pending: VecDeque::new(),\n            pending_mappings: VecDeque::new(),")
    s = replace(s, "        self.next = self.next.checked_add(1).ok_or(E_FAIL)?;",
                "        self.next = self.next.checked_add(1).filter(|&n| n != u64::MAX).ok_or(E_FAIL)?;")
    s = replace(s, "impl Drop for Transfer {\n    fn drop(&mut self) {",
                '''impl Drop for Transfer {
    fn drop(&mut self) {
        if !self.pending_mappings.is_empty() {
            // The mapping queue also owns in-flight native texture/heap
            // references. Signal no earlier than any work issued here.
            let tick = self.next;
            let completed = unsafe { self.fence.GetCompletedValue() };
            if completed != u64::MAX && completed < tick
                && unsafe { self.queue.Signal(&self.fence, tick) }.is_ok()
            {
                let _ = unsafe { self.fence.SetEventOnCompletion(tick, HANDLE::default()) };
            }
            let completed = unsafe { self.fence.GetCompletedValue() };
            if completed == u64::MAX || completed < tick {
                // No retirement proof: deliberately retain these objects
                // until process exit, rather than freeing in-flight memory.
                std::mem::forget(std::mem::take(&mut self.pending_mappings));
                std::mem::forget(std::mem::take(&mut self.pending));
                std::mem::forget(self.queue.clone());
                std::mem::forget(self.fence.clone());
                return;
            }
            self.pending_mappings.clear();
        }''')
    upload = s

    # Preserve the exact upstream file and attribution; only modify the
    # switch and mapping ownership/retirement sections.
    s = pinned(upstream, RESIDENCY)
    s = replace(s, '/// \x60TUXBOX_LAZY_TEXTURES=0\x60 creates every placed image committed, as before.',
                '/// Wormhole: explicitly opt in with TUXBOX_LAZY_TEXTURES=1.')
    s = replace(s, '    !matches!(value.map(str::trim), Some("0" | "off" | "false" | "no"))',
                '    matches!(value.map(str::trim), Some("1"))')
    s = replace(s, '''        let created = created.ok_or(windows::Win32::Foundation::E_POINTER)?;
        let start =''',
                '''        let created = created.ok_or(windows::Win32::Foundation::E_POINTER)?;
        // Native resource references may outlive the Rust Texture wrapper.
        // Attach heap ownership before issuing any mapping work.
        const RESERVED_HEAP: windows::core::GUID =
            windows::core::GUID::from_u128(0x73960d55_0c89_4b1f_b333_f69497034e65);
        unsafe { self.native.SetPrivateDataInterface(&RESERVED_HEAP, &created)? };
        let start =''')
    a = s.index("        let mut mapped = Vec::new();")
    b = s.index("\n        Ok(())\n    }\n}", a)
    s = s[:a] + '''        use windows::Win32::Foundation::{E_FAIL, E_OUTOFMEMORY};
        // Retire only proved completions; UINT64_MAX is the device-removed
        // sentinel, not a successful completion of all queued work.
        if !self.pending_mappings.is_empty() {
            let completed = unsafe { self.fence.GetCompletedValue() };
            if completed == u64::MAX {
                self.failed = Some(E_FAIL);
                return Err(E_FAIL.into());
            }
            while self.pending_mappings.front().is_some_and(|(tick, _)| *tick <= completed) {
                self.pending_mappings.pop_front();
            }
        }
        let needs_mapping = |texture: &std::sync::Arc<Texture>| {
            matches!(&texture.residency, Residency::Reserved { heap, .. } if heap.get().is_none())
        };
        let count = textures.iter().filter(|texture| needs_mapping(texture)).count();
        if count == 0 { return Ok(()); }

        // All fallible CPU allocation and fence-number selection happens
        // before any UpdateTileMappings is issued.
        let mut mapped = Vec::new();
        mapped.try_reserve_exact(count).map_err(|_| E_OUTOFMEMORY)?;
        self.pending_mappings.try_reserve(1).map_err(|_| E_OUTOFMEMORY)?;
        let tick = self.tick()?;
        let mut mapping_error = None;
        for texture in textures {
            match texture.back(device, &self.queue) {
                Ok(true) => mapped.push(texture.clone()),
                Ok(false) => {},
                Err(error) => { mapping_error = Some(error); break; }
            }
        }
        if !mapped.is_empty() {
            // A later failure must not discard the earlier mapping's
            // completion fence or its resource lifetime.
            self.pending_mappings.push_back((tick, mapped));
            if let Err(error) = unsafe { self.queue.Signal(&self.fence, tick) } {
                self.failed = Some(error.code());
                return Err(error);
            }
            for texture in &self.pending_mappings.back().unwrap().1 {
                let mut contents = lock(&texture.contents);
                contents.uploaded = contents.uploaded.max(tick);
            }
        }
        if let Some(error) = mapping_error { return Err(error); }''' + s[b:]
    test = pinned(upstream, TEST)
    test = replace(test, '''fn reserved_images_are_the_default() {
    assert!(parse(None));
    assert!(parse(Some("1")));
    assert!(parse(Some("")));
}''', '''fn reserved_images_require_explicit_opt_in() {
    assert!(!parse(None));
    assert!(parse(Some("1")));
    assert!(parse(Some(" 1 ")));
    assert!(!parse(Some("")));
    assert!(!parse(Some("unexpected")));
}''')
    return old, {PLACEMENT: placement, UPLOAD: upload, RESIDENCY: s, TEST: test}

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--upstream", type=Path, required=True)
    args = parser.parse_args()
    engine, output = args.engine.resolve(), args.output.resolve()
    if output == engine or engine in output.parents or output.exists():
        parser.error("output must be a new directory outside the engine")
    old, new = prepare(engine, args.upstream.resolve())
    output.mkdir(parents=True, mode=0o700)
    receipt = {"upstream": PIN, "files": {}}
    for path in old:
        receipt["files"][path] = {}
        for folder, source in [("before", old[path]), ("after", new[path])]:
            if source is None:
                receipt["files"][path][folder] = None
                continue
            dest = output / folder / path
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_text(source)
            receipt["files"][path][folder] = hashlib.sha256(source.encode()).hexdigest()
    (output / "manifest.json").write_text(json.dumps(receipt, indent=2)+"\n")
    print("Prepared", len(new), "candidate files; no engine files modified.")

if __name__ == "__main__":
    main()
