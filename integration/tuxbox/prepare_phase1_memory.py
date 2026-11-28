#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Review-only phase-1 XMem and descriptor gathering ports."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
from prepare_pipeline_admission import replace

X = "runtime/xmem/src/shared_pages.rs"
P = "runtime/d3d12/src/device/placement.rs"
D = "runtime/d3d12/src/device/placement/descriptors.rs"
S = "runtime/d3d12/src/commands/submit.rs"
T = "runtime/d3d12/src/tests/device/placement/descriptors.rs"
PIN = "8aa4339b24d3d8cef641acfb80a72cb93183e71f"
XMEM_PIN = "f14905bf440137b1ff5ea5f26f01d25314a54cb0"
OLD_HANDLE = "    fn handle(&self) -> Result<*mut c_void, u32> {\n        if let Some(h) = self.handle.get() {\n            return Ok(h.as_raw_handle());\n        }\n        let h = unsafe {\n            CreateFileMappingW(\n                INVALID_HANDLE_VALUE,\n                ptr::null(),\n                PAGE_READWRITE | SEC_RESERVE,\n                (self.bytes >> 32) as u32,\n                self.bytes as u32,\n                ptr::null(),\n            )\n        };\n        if h.is_null() {\n            return Err(unsafe { GetLastError() });\n        }\n        if self.handle.set(unsafe { OwnedHandle::from_raw_handle(h) }).is_ok() {\n            let raw = self.handle.get().unwrap().as_raw_handle();\n            self.committed.store(commit_whole(raw, self.bytes as usize), Ordering::Release);\n        }\n        Ok(self.handle.get().unwrap().as_raw_handle())\n    }\n\n"
# Exact committed-first implementation already present in the local engine (#367).
LOCAL_HANDLE = "    fn handle(&self) -> Result<*mut c_void, u32> {\n        if let Some(h) = self.handle.get() {\n            return Ok(h.as_raw_handle());\n        }\n        let create = |flags| unsafe {\n            CreateFileMappingW(\n                INVALID_HANDLE_VALUE,\n                ptr::null(),\n                PAGE_READWRITE | flags,\n                (self.bytes >> 32) as u32,\n                self.bytes as u32,\n                ptr::null(),\n            )\n        };\n        // Wine answers VirtualQuery on a view of a SEC_RESERVE section with a\n        // wineserver request, even once every page is committed. Create the\n        // section committed so queries stay local; reserve only if that fails.\n        let mut h = create(0);\n        let whole = !h.is_null();\n        if !whole {\n            h = create(SEC_RESERVE);\n        }\n        if h.is_null() {\n            return Err(unsafe { GetLastError() });\n        }\n        if self.handle.set(unsafe { OwnedHandle::from_raw_handle(h) }).is_ok() {\n            if whole {\n                self.committed.store(true, Ordering::Release);\n                return Ok(self.handle.get().unwrap().as_raw_handle());\n            }\n            let raw = self.handle.get().unwrap().as_raw_handle();\n            self.committed.store(commit_whole(raw, self.bytes as usize), Ordering::Release);\n        }\n        Ok(self.handle.get().unwrap().as_raw_handle())\n    }\n\n"
OLD_SUBMIT = "/// Add the placed textures viewed in `heaps` to a batch's reads. The batch\n/// cannot write through these ranges, so a writable view there is a read too.\npub(crate) unsafe fn gather_reads(device: *mut c_void, heaps: &[Range<usize>], textures: &mut Vec<Arc<Texture>>) {\n    let device = unsafe { &*device.cast::<Device>() };\n    device.state.placements.views.gather_reads(heaps, textures);\n}\n\n// Descriptor contents may change after command-list Close. Resolve SRVs in the\n// shader-visible heaps that actually participated in a draw or dispatch.\npub(crate) unsafe fn submit(\n    device: *mut c_void,\n    queue: &ID3D12CommandQueue,\n    access: &QueueAccess,\n    textures: &mut Vec<Arc<Texture>>,\n    writes: &mut Vec<Arc<Texture>>,\n    heaps: &[Range<usize>],\n    holds: Option<held::Waits>,\n    execute: impl FnOnce() -> Result<()>,\n) -> Result<()> {\n    let device = unsafe { &*device.cast::<Device>() };\n    let placements = &device.state.placements;\n    placements.views.gather(heaps, textures, writes);\n"
NEW_SUBMIT = "// Descriptor contents may change after command-list Close. Resolve SRVs in the\n// shader-visible heaps that actually participated in a draw or dispatch.\n// The batch cannot write through `read_heaps`, so a writable view there is a read.\npub(crate) unsafe fn submit(\n    device: *mut c_void,\n    queue: &ID3D12CommandQueue,\n    access: &QueueAccess,\n    textures: &mut Vec<Arc<Texture>>,\n    writes: &mut Vec<Arc<Texture>>,\n    heaps: &[Range<usize>],\n    read_heaps: &[Range<usize>],\n    holds: Option<held::Waits>,\n    execute: impl FnOnce() -> Result<()>,\n) -> Result<()> {\n    let device = unsafe { &*device.cast::<Device>() };\n    let placements = &device.state.placements;\n    placements.views.gather(heaps, read_heaps, textures, writes);\n"
OLD_CALL = "                placement::gather_reads(parent(&queue.parent), &read_views.borrow(), &mut textures);\n                placement::submit(\n                    parent(&queue.parent),\n                    &queue.native,\n                    &queue.state.placement,\n                    &mut textures,\n                    &mut writes,\n                    &shader_views,\n"
NEW_CALL = "                placement::submit(\n                    parent(&queue.parent),\n                    &queue.native,\n                    &queue.state.placement,\n                    &mut textures,\n                    &mut writes,\n                    &shader_views,\n                    &read_views.borrow(),\n"
BLOBS = {D: "70fcc6ec42224fb0d47134b8520b4dbfefa14d08",
         T: "55e880c0ac55151f0804bd5a0f0e38d75549c248"}
OLD_DESCRIPTOR = "c5dd393aef8b4495003fd5485260a9a60eb5b080"

# Per-section cold initialization; unrelated sections do not share a lock.
NEW_HANDLE = '''    fn handle(&self) -> Result<*mut c_void, u32> {
        if let Some(h) = self.handle.get() {
            return Ok(h.as_raw_handle());
        }
        let _init = self.init.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(h) = self.handle.get() {
            return Ok(h.as_raw_handle());
        }
        let create = |flags| unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                ptr::null(),
                PAGE_READWRITE | flags,
                (self.bytes >> 32) as u32,
                self.bytes as u32,
                ptr::null(),
            )
        };
        // Upstream #367: committed sections avoid a wineserver round trip
        // for VirtualQuery. Retain the old reserve/commit fallback.
        let mut h = create(0);
        let direct = !h.is_null();
        if !direct { h = create(SEC_RESERVE); }
        if h.is_null() { return Err(unsafe { GetLastError() }); }
        let owner = unsafe { OwnedHandle::from_raw_handle(h) };
        let committed = direct || commit_whole(owner.as_raw_handle(), self.bytes as usize);
        self.committed.store(committed, Ordering::Release);
        // All writers hold init; publish after the commit decision.
        let _ = self.handle.set(owner);
        Ok(self.handle.get().unwrap().as_raw_handle())
    }

'''

def blob(data):
    return hashlib.sha1(f"blob {len(data)}\0".encode()+data).hexdigest()

def pinned(upstream, path):
    raw = subprocess.check_output(["git","-C",str(upstream),"show",f"{PIN}:{path}"])
    if blob(raw) != BLOBS[path]:
        raise ValueError(f"unexpected upstream blob {path}")
    return raw.decode()

def prepare_xmem(x):
    for anchor in ("handle: OnceLock<OwnedHandle>", "committed: AtomicBool",
                   "fn commit_whole(handle: *mut c_void, bytes: usize) -> bool",
                   "if !self.committed.load(Ordering::Acquire)"):
        if anchor not in x:
            raise ValueError(f"missing XMem protocol anchor: {anchor}")
    x=replace(x,"    handle: OnceLock<OwnedHandle>,",
                "    handle: OnceLock<OwnedHandle>,\n    init: std::sync::Mutex<()>,")
    x=replace(x,"            handle: OnceLock::new(),",
                "            handle: OnceLock::new(),\n            init: std::sync::Mutex::new(()),")
    # Match the entire function boundary, not a prefix or fuzzy diff.
    start = x.index("    fn handle(&self)")
    end = x.index("    pub(super) fn map(", start)
    current = x[start:end]
    if current not in (OLD_HANDLE, LOCAL_HANDLE):
        raise ValueError("unreviewed XMem handle implementation")
    x=replace(x,current,NEW_HANDLE)
    return x

def prepare(engine, upstream):
    old = {}
    for path in (X,P,D,S):
        source=engine/path
        if not source.is_file() or source.is_symlink():
            raise ValueError(f"expected regular source: {path}")
        old[path]=source.read_bytes().decode()
    if (engine/T).exists() or (engine/T).is_symlink():
        raise ValueError("local descriptor tests already exist")
    old[T]=None
    if blob(old[D].encode()) != OLD_DESCRIPTOR:
        raise ValueError("descriptor source differs from exact reviewed blob")
    x=prepare_xmem(old[X])
    return old,{X:x,P:replace(old[P],OLD_SUBMIT,NEW_SUBMIT),
                D:pinned(upstream,D),S:replace(old[S],OLD_CALL,NEW_CALL),T:pinned(upstream,T)}

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine",type=Path)
    parser.add_argument("output",type=Path)
    parser.add_argument("--upstream",type=Path,required=True)
    a=parser.parse_args()
    engine,out=a.engine.resolve(),a.output.resolve()
    if out.exists() or out==engine or engine in out.parents:
        parser.error("output must be fresh and outside the input engine")
    old,new=prepare(engine,a.upstream.resolve())
    out.mkdir(mode=0o700,parents=True)
    receipt={"upstream":[XMEM_PIN,PIN],"files":{}}
    for path in new:
        receipt["files"][path]={}
        for folder,value in (("before",old[path]),("after",new[path])):
            receipt["files"][path][folder]=None if value is None else hashlib.sha256(value.encode()).hexdigest()
            if value is not None:
                dest=out/folder/path
                dest.parent.mkdir(parents=True,exist_ok=True)
                dest.write_bytes(value.encode())
    (out/"manifest.json").write_text(json.dumps(receipt,indent=2)+"\n")
    print("Prepared phase-1 memory candidate; input engine unchanged.")

if __name__=="__main__":
    main()
