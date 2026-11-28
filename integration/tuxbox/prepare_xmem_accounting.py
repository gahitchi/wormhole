#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Extend existing opt-in XMem backing statistics, without touching guest data."""
import argparse
import hashlib
import json
from pathlib import Path
from prepare_pipeline_admission import replace

X = "runtime/xmem/src/shared_pages.rs"
B = "runtime/xmem/src/physical_pages/backing.rs"

def prepare(engine):
    old={}
    for path in (X,B):
        source=engine/path
        if not source.is_file() or source.is_symlink():
            raise ValueError(f"expected regular source {path}")
        old[path]=source.read_bytes().decode()
    x=old[X]
    if "init: std::sync::Mutex<()>" not in x:
        raise ValueError("apply committed-first section port first")
    x=replace(x,"    fn handle(&self) -> Result<*mut c_void, u32> {",
              '''    // Logical capacity, not physical residency. Whole-commit state
    // is published before the initialized handle by the phase-1 port.
    pub(super) fn accounting(&self) -> (u64, bool, bool) {
        let initialized = self.handle.get().is_some();
        (self.bytes, initialized, initialized && self.committed.load(Ordering::Acquire))
    }

    fn handle(&self) -> Result<*mut c_void, u32> {''')
    b=old[B]
    if 'std::env::var("TUXBOX_TRACE_XMEM_BACKING").as_deref() == Ok("1")' not in b:
        raise ValueError("missing existing opt-in statistics gate")
    b=replace(b,'''        let mut seen_arenas: HashMap<usize, usize> = HashMap::new();
        for page in self.pages.values() {''',
              '''        let mut seen_arenas: HashMap<usize, usize> = HashMap::new();
        // This runs only inside the existing five-second opt-in sampler.
        // Deduplicate section capacity, but never log addresses or contents.
        let mut seen_sections = HashSet::new();
        let mut section_complete = true;
        let (mut section_bytes, mut initialized_bytes, mut whole_bytes) = (0u64, 0u64, 0u64);
        let (mut saved_bytes, mut saved_capacity) = (0u64, 0u64);
        let (mut unbacked, mut private_view, mut private_arena, mut shared) = (0usize, 0usize, 0usize, 0usize);
        for page in self.pages.values() {
            saved_bytes = saved_bytes.saturating_add(page.saved.len() as u64);
            saved_capacity = saved_capacity.saturating_add(page.saved.capacity() as u64);
            match &page.backing {
                PageBacking::Unbacked => unbacked += 1,
                PageBacking::PrivateView(_) => private_view += 1,
                PageBacking::PrivateArena { .. } => private_arena += 1,
                PageBacking::SharedSection => shared += 1,
            }
            if section_complete {
                let key = Arc::as_ptr(&page.section);
                if !seen_sections.contains(&key) {
                    if seen_sections.try_reserve(1).is_err() {
                        section_complete = false;
                    } else {
                        seen_sections.insert(key);
                        let (bytes, initialized, whole) = page.section.accounting();
                        section_bytes = section_bytes.saturating_add(bytes);
                        if initialized { initialized_bytes = initialized_bytes.saturating_add(bytes); }
                        if whole { whole_bytes = whole_bytes.saturating_add(bytes); }
                    }
                }
            }''')
    b=replace(b,'''        unsafe { OutputDebugStringA(msg.as_ptr()) };
    }

    pub(super) fn commit_hold''',
              '''        unsafe { OutputDebugStringA(msg.as_ptr()) };
        let details = format!(
            "TuxBox xmem: WORMHOLE_BACKING section_complete={} sections={} section_bytes={} initialized_bytes={} whole_commit_bytes={} saved_bytes={} saved_capacity={} unbacked_pages={} private_view_pages={} private_arena_pages={} shared_pages={} arena_bytes={} deferred={}\\n\\0",
            u8::from(section_complete), seen_sections.len(), section_bytes, initialized_bytes,
            whole_bytes, saved_bytes, saved_capacity, unbacked, private_view, private_arena,
            shared, arena_bytes, self.deferred_unmaps.len(),
        );
        // Section totals are incomplete if the scratch set could not grow.
        // All categories are logical and can overlap; do not sum as RSS.
        unsafe { OutputDebugStringA(details.as_ptr()) };
    }

    pub(super) fn commit_hold''')
    return old,{X:x,B:b}

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine",type=Path)
    parser.add_argument("output",type=Path)
    a=parser.parse_args()
    engine,out=a.engine.resolve(),a.output.resolve()
    if out.exists() or out==engine or engine in out.parents:
        parser.error("output must be fresh and outside the input engine")
    old,new=prepare(engine)
    out.mkdir(mode=0o700,parents=True)
    receipt={}
    for path in new:
        receipt[path]={}
        for folder,value in (("before",old[path]),("after",new[path])):
            receipt[path][folder]=hashlib.sha256(value.encode()).hexdigest()
            dest=out/folder/path
            dest.parent.mkdir(parents=True,exist_ok=True)
            dest.write_bytes(value.encode())
    (out/"manifest.json").write_text(json.dumps(receipt,indent=2)+"\n")
    print("Prepared opt-in aggregate XMem accounting; no input changes.")

if __name__=="__main__":
    main()
