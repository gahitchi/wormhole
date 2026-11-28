#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Review-only port of upstream texture digest baselines and scratch reuse."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
from prepare_pipeline_admission import replace

PIN = "cba382c4545575dc23e296e70c0e4a3de5608026"
SCRATCH_PIN = "6c16526feeecb6fcf478a63958d5a6df50e9ff08"
D = "runtime/d3d12/src/"
P = D + "device/placement.rs"
U = D + "device/placement/upload.rs"
W = D + "device/placement/writeback.rs"
DIGEST = D + "device/placement/digest.rs"
TEST = D + "tests/device/placement/contents.rs"
BLOBS = {DIGEST: "040bd41fb989b531299e26d939f2a573523b686b",
         TEST: "f940f1f5e604eeb87d784e8272dd256977883ed5"}
OLD_TEST = "7cc82729dc3fd4e58bd34735e6ff053bb4a5ce3b"
OLD_STORE = "impl Contents {\n    /// Keep `bytes` as mip `level`'s snapshot and return the one it replaces,\n    /// for reuse as scratch.\n    fn store(&mut self, level: usize, bytes: Vec<u8>) -> Vec<u8> {\n        // The bytes arrive in the upload scratch buffer, which keeps the\n        // capacity of the largest mip it has compared, with those pages\n        // touched. Snapshots last as long as their texture, so let the system\n        // reclaim the whole pages past this mip's bytes. Shrinking would not:\n        // Wine shrinks a large heap block in place and keeps its pages.\n        let start = (bytes.as_ptr() as usize + bytes.len()).next_multiple_of(4096);\n        let end = (bytes.as_ptr() as usize + bytes.capacity()) & !4095;\n        if end >= start + (64 << 10) {\n            // SAFETY: whole pages inside the Vec's own allocation and past its\n            // length. MEM_RESET keeps them committed; only their contents,\n            // which the Vec does not read, are discarded.\n            unsafe {\n                windows::Win32::System::Memory::VirtualAlloc(\n                    Some(start as *const c_void), end - start,\n                    windows::Win32::System::Memory::MEM_RESET, windows::Win32::System::Memory::PAGE_READWRITE,\n                );\n            }\n        }\n        std::mem::replace(&mut self.previous[level], bytes)\n    }\n}\n\n"
SNAPSHOT = "    fn snapshot_mip(&self, mip: &Mip, output: &mut Vec<u8>) -> Result<bool> {\n        let size = (mip.source.end - mip.source.start) as usize;\n        output.clear();\n        output.try_reserve_exact(size).map_err(|_| E_OUTOFMEMORY)?;\n        output.resize(size, 0);\n        if !super::heap::backing::read_guest_bytes(self.address + mip.source.start, output) {\n            output.clear();\n            return Ok(false);\n        }\n        Ok(true)\n    }\n\n"
TEST_MOD = '#[cfg(test)]\n#[path = "../tests/device/placement/contents.rs"]\nmod tests;\n'
READ_MIP = '''
    /// A successful read must cover the whole mip; failed reads are not used.
    fn read_mip<'a>(&self, mip: &Mip, scratch: &'a mut Vec<u8>) -> Result<Option<&'a [u8]>> {
        let size = (mip.source.end - mip.source.start) as usize;
        if scratch.len() < size {
            scratch.try_reserve_exact(size - scratch.len()).map_err(|_| E_OUTOFMEMORY)?;
            scratch.resize(size, 0);
        }
        let bytes = &mut scratch[..size];
        Ok(super::heap::backing::read_guest_bytes(self.address + mip.source.start, bytes).then_some(&*bytes))
    }

'''
OLD_CHANGED = '''            if !self.snapshot_mip(mip, scratch)? {
                contents.previous[level].clear();
                continue;
            }
            if *scratch != contents.previous[level] {
                changes.push(upload::Change {
                    texture: self.clone(),
                    level,
                    bytes: std::mem::take(scratch),
                });
            }'''
NEW_CHANGED = '''            let Some(bytes) = self.read_mip(mip, scratch)? else {
                contents.previous[level] = None;
                continue;
            };
            let digest = Digest::of(bytes);
            if contents.previous[level] != Some(digest) {
                let mut owned = Vec::new();
                owned.try_reserve_exact(bytes.len()).map_err(|_| E_OUTOFMEMORY)?;
                owned.extend_from_slice(bytes);
                changes.try_reserve(1).map_err(|_| E_OUTOFMEMORY)?;
                changes.push(upload::Change {
                    texture: self.clone(),
                    level,
                    bytes: owned,
                    digest,
                });
            }'''

def blob(data):
    return hashlib.sha1(f"blob {len(data)}\0".encode() + data).hexdigest()

def pinned(upstream, path):
    raw = subprocess.check_output(["git", "-C", str(upstream), "show", f"{PIN}:{path}"])
    if blob(raw) != BLOBS[path]:
        raise ValueError(f"unexpected upstream blob {path}")
    return raw.decode()

def prepare(engine, upstream):
    old = {path: (engine/path).read_text() for path in (P,U,W)}
    if (engine/DIGEST).exists() or (engine/DIGEST).is_symlink():
        raise ValueError("digest module already exists")
    old[DIGEST] = None
    old[TEST] = (engine/TEST).read_text() if (engine/TEST).exists() else None
    if (engine/TEST).is_symlink() or (old[TEST] is not None and blob(old[TEST].encode()) != OLD_TEST):
        raise ValueError("local snapshot tests differ; review instead of overwriting")
    s = old[P]
    s = replace(s, "mod descriptors;", "mod descriptors;\nmod digest;")
    s = replace(s, "use super::Device;", "use digest::Digest;\nuse super::Device;")
    s = replace(s, '''    // An exact copy makes writes to shared pages and all-zero rewrites observable.
    previous: Vec<Vec<u8>>,''',
                '''    // Last complete guest mip, or None before an upload/publication.
    previous: Vec<Option<Digest>>,''')
    if "impl Contents {" in s:
        s = replace(s, OLD_STORE, "")
    s = replace(s, "previous: vec![Vec::new(); mips.len()],", "previous: vec![None; mips.len()],")
    # The scratch optimization relies on complete reads. Require the exact
    # established snapshot method; keep its writeback behavior unchanged.
    s = replace(s, SNAPSHOT, SNAPSHOT+READ_MIP)
    s = replace(s, OLD_CHANGED, NEW_CHANGED)
    if old[TEST] is None:
        if TEST_MOD in s:
            raise ValueError("test module refers to missing local file")
        s += "\n"+TEST_MOD
    elif s.count(TEST_MOD) != 1:
        raise ValueError("unrecognized contents test module")
    placement = s
    s = old[U]
    s = replace(s, "use super::{Texture, committed, lock};", "use super::{Digest, Texture, committed, lock};")
    s = replace(s, "    pub(super) bytes: Vec<u8>,\n}", "    pub(super) bytes: Vec<u8>,\n    pub(super) digest: Digest,\n}")
    candidates = [
        "            self.scratch = std::mem::replace(&mut state.previous[change.level], change.bytes);",
        "            self.scratch = state.store(change.level, change.bytes);",
    ]
    match = [line for line in candidates if line in s]
    if len(match) != 1:
        raise ValueError("unrecognized upload baseline publication")
    s = replace(s, match[0], "            state.previous[change.level] = Some(change.digest);")
    upload = s
    s = old[W]
    s = replace(s, "use super::{Texture, committed, lock};", "use super::{Digest, Texture, committed, lock};")
    s = replace(s, "                    state.previous[level].clear();", "                    state.previous[level] = None;")
    s = replace(s, "                texture.snapshot_mip(mip, &mut state.previous[level])?;",
                "                state.previous[level] = texture.snapshot_mip(mip, &mut tiled)?.then(|| Digest::of(&tiled));")
    # Fail closed if there are additional baseline sites not accounted for.
    for path, content, expected in ((P,placement,3),(U,upload,1),(W,s,2)):
        if content.count(".previous[") != expected - (1 if path == P else 0):
            raise ValueError(f"unexpected additional snapshot consumers: {path}")
    new = {P:placement,U:upload,W:s,DIGEST:pinned(upstream,DIGEST),TEST:pinned(upstream,TEST)}
    return old,new

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--upstream",type=Path,required=True)
    a = parser.parse_args()
    engine,out = a.engine.resolve(),a.output.resolve()
    if out.exists() or out==engine or engine in out.parents:
        parser.error("output must be fresh and outside the engine")
    old,new = prepare(engine,a.upstream.resolve())
    out.mkdir(mode=0o700,parents=True)
    report = {"upstream":[PIN,SCRATCH_PIN],"files":{}}
    for path,after in new.items():
        report["files"][path]={}
        for folder,value in (("before",old[path]),("after",after)):
            report["files"][path][folder] = None if value is None else hashlib.sha256(value.encode()).hexdigest()
            if value is not None:
                dest=out/folder/path
                dest.parent.mkdir(parents=True,exist_ok=True)
                dest.write_text(value)
    (out/"manifest.json").write_text(json.dumps(report,indent=2)+"\n")
    print("Prepared digest and reusable scratch candidate; engine unchanged.")

if __name__=="__main__":
    main()
