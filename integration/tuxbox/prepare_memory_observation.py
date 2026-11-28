#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Review-only memory retention corrections and opt-in owner-byte observations."""
import argparse
import hashlib
import json
from pathlib import Path
from prepare_pipeline_admission import replace

D = "runtime/d3d12/src/"
DIAG = D + "diagnostics.rs"
FRAME = D + "device/frame_events.rs"
MIRROR = D + "device/views/mirrors.rs"
POOL = D + "commands/list_memory.rs"
SHADOW = D + "device/heap/shadow.rs"
HEAP = D + "device/heap.rs"
POOL_TEST = D + "tests/commands/list_memory.rs"
SHADOW_TEST = D + "tests/device/heap_shadow.rs"

MODULE = r'''
// BEGIN WORMHOLE MEMORY OBSERVATION
// Logical owner bytes, not actual residency. No additional resource ownership.
pub(crate) mod memory {
    use std::sync::{Mutex, OnceLock};
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    pub(crate) fn enabled() -> bool {
        static ENABLED: OnceLock<bool> = OnceLock::new();
        *ENABLED.get_or_init(|| std::env::var_os("WORMHOLE_MEMORY_TELEMETRY")
            .is_some_and(|v| v == "1"))
    }
    pub(crate) struct Counter {
        acquired: AtomicU64,
        released: AtomicU64,
        acquisitions: AtomicU64,
    }
    impl Counter {
        const fn new() -> Self {
            Self { acquired: AtomicU64::new(0), released: AtomicU64::new(0),
                acquisitions: AtomicU64::new(0) }
        }
        fn record_acquire(&self, bytes: u64) {
            self.acquired.fetch_add(bytes, Relaxed);
            self.acquisitions.fetch_add(1, Relaxed);
        }
        pub(crate) fn acquire(&self, bytes: u64) {
            if enabled() && bytes != 0 { self.record_acquire(bytes); }
        }
        pub(crate) fn release(&self, bytes: u64) {
            if enabled() && bytes != 0 { self.released.fetch_add(bytes, Relaxed); }
        }
        fn snapshot(&self) -> (u64, u64, u64) {
            // Independent monotonic readings, not an atomic census.
            let released = self.released.load(Relaxed);
            let acquired = self.acquired.load(Relaxed);
            (acquired, released, self.acquisitions.load(Relaxed))
        }
    }

    pub(crate) static CBV: Counter = Counter::new();
    pub(crate) static SRV: Counter = Counter::new();
    pub(crate) static COMMAND_POOL: Counter = Counter::new();
    pub(crate) static SHADOW_PAGES: Counter = Counter::new();
    pub(crate) static SHADOW_BASELINE: Counter = Counter::new();
    pub(crate) static RENDER_HEAP_OWNER: Counter = Counter::new();

    pub(crate) fn sample() {
        if !enabled() { return; }
        static LAST: Mutex<Option<Instant>> = Mutex::new(None);
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let Ok(mut last) = LAST.try_lock() else { return };
        let now = Instant::now();
        if last.is_some_and(|t| now.duration_since(t) < Duration::from_secs(2)) { return; }
        *last = Some(now);
        let id = NEXT.fetch_add(1, Relaxed);
        drop(last);
        let ms = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
        for (category, counter) in [
            ("cbv", &CBV), ("srv", &SRV), ("command_pool", &COMMAND_POOL),
            ("shadow_pages", &SHADOW_PAGES), ("shadow_baseline", &SHADOW_BASELINE),
            ("render_heap_owner", &RENDER_HEAP_OWNER),
        ] {
            let (acquired, released, count) = counter.snapshot();
            super::log(&format!(
                "WORMHOLE_MEM pid={} sample={id} unix_ms={ms} class={category} acquired_bytes={acquired} released_bytes={released} acquisitions={count}",
                std::process::id()));
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn byte_counters_report_acquisitions_and_releases_independently() {
            let c = Counter::new();
            c.record_acquire(4096);
            c.record_acquire(1024);
            c.released.fetch_add(4096, Relaxed);
            assert_eq!(c.snapshot(), (5120, 4096, 2));
        }
    }
}
// END WORMHOLE MEMORY OBSERVATION
'''

def prepare(engine):
    old = {p: (engine / p).read_text() for p in (DIAG, FRAME, MIRROR, POOL, SHADOW, HEAP, POOL_TEST, SHADOW_TEST)}
    new = dict(old)
    new[DIAG] = replace(old[DIAG], "pub(crate) fn logging() -> bool {", MODULE + "\npub(crate) fn logging() -> bool {")
    new[FRAME] = replace(old[FRAME], 'pub(crate) unsafe fn display_flip(identity: *mut c_void, token: u64) {\n',
                         'pub(crate) unsafe fn display_flip(identity: *mut c_void, token: u64) {\n    crate::diagnostics::memory::sample();\n')
    s = old[MIRROR]
    s = replace(s, '    cbv_mirrors().lock().unwrap_or_else(|error| error.into_inner()).push(mirror.clone());',
                '    cbv_mirrors().lock().unwrap_or_else(|error| error.into_inner()).push(mirror.clone());\n    crate::diagnostics::memory::CBV.acquire(capacity as u64);')
    s = replace(s, '    srv_mirrors().lock().unwrap_or_else(|error| error.into_inner()).push(mirror);',
                '    srv_mirrors().lock().unwrap_or_else(|error| error.into_inner()).push(mirror);\n    crate::diagnostics::memory::SRV.acquire(capacity as u64);')
    new[MIRROR] = s

    s = old[POOL]
    s = replace(s, 'fn take_chunk(free: &mut Vec<Chunk>, bytes: usize) -> Option<Chunk> {\n    if let Some(index) = free.iter().position(|chunk| chunk.size >= bytes) {',
                '''fn best_fit_index(free: &[Chunk], bytes: usize) -> Option<usize> {
    free.iter().enumerate().filter(|(_, chunk)| chunk.size >= bytes)
        .min_by_key(|(_, chunk)| chunk.size).map(|(index, _)| index)
}

fn take_chunk(free: &mut Vec<Chunk>, bytes: usize) -> Option<Chunk> {
    if let Some(index) = best_fit_index(free, bytes) {''')
    s = replace(s, '    (!base.is_null()).then(|| Chunk { base: base as usize, size })',
                '''    if base.is_null() { return None; }
    crate::diagnostics::memory::COMMAND_POOL.acquire(size as u64);
    Some(Chunk { base: base as usize, size })''')
    new[POOL] = s
    new[POOL_TEST] = old[POOL_TEST] + '''
#[test]
fn best_fit_keeps_large_chunks_for_larger_requests() {
    let chunks = [
        Chunk { base: 1, size: 8 << 20 },
        Chunk { base: 2, size: 1 << 20 },
        Chunk { base: 3, size: 3 << 20 },
    ];
    assert_eq!(best_fit_index(&chunks, 1 << 20), Some(1));
    assert_eq!(best_fit_index(&chunks, 2 << 20), Some(2));
    assert_eq!(best_fit_index(&chunks, 9 << 20), None);
}
'''

    s = old[SHADOW]
    s = replace(s, '''impl Drop for ShadowPages {
    fn drop(&mut self) {''',
                '''impl Drop for ShadowPages {
    fn drop(&mut self) {
        let baseline = self.state.get_mut().unwrap_or_else(|e| e.into_inner()).baseline.capacity();
        crate::diagnostics::memory::SHADOW_BASELINE.release(baseline as u64);
        crate::diagnostics::memory::SHADOW_PAGES.release(self.size as u64);''')
    s = replace(s, '''        guard.0 = 0;
        Ok(Arc::new(Self {''',
                '''        guard.0 = 0;
        crate::diagnostics::memory::SHADOW_BASELINE.acquire(baseline.capacity() as u64);
        crate::diagnostics::memory::SHADOW_PAGES.acquire(size as u64);
        Ok(Arc::new(Self {''')
    s = replace(s, '''        if !self.pin_live.load(Ordering::Acquire) {
            state.retired = true;
            return false;
        }''',
                '''        if !self.pin_live.load(Ordering::Acquire) {
            state.retired = true;
            // Retirement is permanent; no future diff reads the baseline.
            // Keep the GPU-visible shadow and its pin/heap ownership intact.
            let old = std::mem::take(&mut state.baseline);
            let capacity = old.capacity();
            drop(old);
            crate::diagnostics::memory::SHADOW_BASELINE.release(capacity as u64);
            return false;
        }''')
    new[SHADOW] = s
    new[SHADOW_TEST] = replace(old[SHADOW_TEST], '    assert!(shadow.is_retired());',
                               '''    assert!(shadow.is_retired());
    assert_eq!(shadow.state.lock().unwrap().baseline.capacity(), 0);
    assert!(!shadow.sync_cpu_writes());''')
    s = old[HEAP]
    s = replace(s, '''pub(super) struct RenderHeap {
    native: ID3D12Heap,
    end: u64,
}''',
                '''pub(super) struct RenderHeap {
    native: ID3D12Heap,
    end: u64,
    observed_bytes: u64,
}
impl Drop for RenderHeap {
    fn drop(&mut self) {
        // The native heap can outlive this wrapper through resource references.
        crate::diagnostics::memory::RENDER_HEAP_OWNER.release(self.observed_bytes);
    }
}''')
    s = replace(s, '''        let heap = Arc::new(RenderHeap { native: native.ok_or(E_POINTER)?, end: stop });''',
                '''        let native = native.ok_or(E_POINTER)?;
        let observed_bytes = desc.SizeInBytes;
        let heap = Arc::new(RenderHeap { native, end: stop, observed_bytes });
        crate::diagnostics::memory::RENDER_HEAP_OWNER.acquire(observed_bytes);''')
    new[HEAP] = s
    return old, new

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    engine, output = args.engine.resolve(), args.output.resolve()
    if output == engine or engine in output.parents or output.exists():
        parser.error("output must be a new directory outside the engine")
    old, new = prepare(engine)
    output.mkdir(parents=True, mode=0o700)
    receipt = {}
    for p in old:
        receipt[p] = {}
        for folder, source in [("before", old[p]), ("after", new[p])]:
            dest = output / folder / p
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_text(source)
            receipt[p][folder] = hashlib.sha256(source.encode()).hexdigest()
    (output / "manifest.json").write_text(json.dumps(receipt, indent=2)+"\n")
    print("Prepared", len(receipt), "candidate files; no engine files modified.")

if __name__ == "__main__":
    main()
