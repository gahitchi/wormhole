#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Prepare transactional native render-heap publication and allocation attribution."""
import argparse
import hashlib
import json
from pathlib import Path
from prepare_pipeline_admission import replace
from prepare_memory_observation import DIAG, HEAP

HELPER = r'''
// BEGIN WORMHOLE HEAP PUBLICATION
// A new heap is not a reusable generation until its first native placement
// succeeds. Keep the existing map intact on failure. The caller serializes
// new heap creation/publication under the same registry mutex.
fn publish_after_placement<V, T, E>(
    heaps: &mut std::collections::BTreeMap<u64, V>,
    start: u64,
    stop: u64,
    value: V,
    place: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    let resource = place()?;
    // Same removal interval as the original allocator, without a temporary
    // vector of keys. No GPU owner is released by removing a weak reference.
    heaps.retain(|&base, _| base < start || base >= stop);
    heaps.insert(start, value);
    Ok(resource)
}

#[cfg(test)]
mod wormhole_heap_publication_tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn failed_first_placement_preserves_every_previous_mapping() {
        let mut map = BTreeMap::from([(0, 1), (64, 2), (128, 3)]);
        let before = map.clone();
        let result = publish_after_placement(&mut map, 0, 128, 4, || Err::<(), _>(7));
        assert_eq!(result, Err(7));
        assert_eq!(map, before);
    }

    #[test]
    fn success_preserves_original_half_open_replacement_semantics() {
        let mut map = BTreeMap::from([(0, 1), (64, 2), (128, 3), (192, 4)]);
        assert_eq!(publish_after_placement(&mut map, 64, 192, 5, || Ok::<_, ()>(19)), Ok(19));
        assert_eq!(map, BTreeMap::from([(0, 1), (64, 5), (192, 4)]));
    }
}
// END WORMHOLE HEAP PUBLICATION
'''

def prepare(engine):
    old = {p: (engine / p).read_text() for p in (DIAG, HEAP)}
    s = old[DIAG]
    s = replace(s, '    pub(crate) static RENDER_HEAP_OWNER: Counter = Counter::new();',
                '''    pub(crate) static RENDER_HEAP_OWNER: Counter = Counter::new();
    pub(crate) static HEAP_REUSE: Counter = Counter::new();
    pub(crate) static HEAP_CREATE: Counter = Counter::new();
    pub(crate) static HEAP_EXPANDED: Counter = Counter::new();
    pub(crate) static HEAP_REPLACEMENT: Counter = Counter::new();
    pub(crate) static HEAP_CREATE_FAILED: Counter = Counter::new();
    pub(crate) static HEAP_PLACE_FAILED: Counter = Counter::new();''')
    s = replace(s, '''                std::process::id()));
        }
    }

    #[cfg(test)]
    mod tests {''',
                '''                std::process::id()));
        }
        // Separate cumulative event counts, never sum these with owner bytes.
        for (category, counter) in [
            ("reuse", &HEAP_REUSE), ("create", &HEAP_CREATE),
            ("expanded", &HEAP_EXPANDED), ("replacement", &HEAP_REPLACEMENT),
            ("create_failed", &HEAP_CREATE_FAILED), ("place_failed", &HEAP_PLACE_FAILED),
        ] {
            let (bytes, _, count) = counter.snapshot();
            super::log(&format!(
                "WORMHOLE_HEAP pid={} sample={id} unix_ms={ms} class={category} bytes={bytes} count={count}",
                std::process::id()));
        }
    }

    #[cfg(test)]
    mod tests {''')
    diag = s
    s = old[HEAP]
    s = replace(s, 'impl RenderHeaps {', HELPER + '\nimpl RenderHeaps {')
    s = replace(s, '''    fn acquire(&self, device: &ID3D12Device, address: u64, end: u64, alignment: u64, renderable: bool)
        -> windows::core::Result<(std::sync::Arc<RenderHeap>, u64)> {
        use std::sync::Arc;''',
                '''    fn acquire_and_place<T>(&self, device: &ID3D12Device, address: u64, end: u64,
        alignment: u64, renderable: bool,
        place: impl FnOnce(&ID3D12Heap, u64) -> windows::core::Result<T>)
        -> windows::core::Result<(std::sync::Arc<RenderHeap>, T)> {
        use std::sync::Arc;
        use crate::diagnostics::memory as trace;
        let requested = end.checked_sub(address).filter(|&n| n != 0).ok_or(E_INVALIDARG)?;
        if alignment == 0 { return Err(E_INVALIDARG.into()); }''')
    s = replace(s, '''            return Ok((heap, address - base));''',
                '''            // Existing generation is pinned by this Arc, so reuse does
            // not hold the registry lock across the native placement call.
            drop(heaps);
            let resource = place(&heap.native, address - base).inspect_err(|_| {
                trace::HEAP_PLACE_FAILED.acquire(requested);
            })?;
            trace::HEAP_REUSE.acquire(requested);
            return Ok((heap, resource));''')
    s = replace(s, '''        let overlapped: Vec<u64> = heaps.range(start..stop).map(|(&base, _)| base).collect();
        for base in overlapped {
            heaps.remove(&base);
        }
        let desc = D3D12_HEAP_DESC {''',
                '''        // Do not discard any live lookup before CreateHeap and first
        // placement succeed. Otherwise an OOM destroys useful reuse state.
        let replaces = heaps.range(start..stop).next().is_some();
        let desc = D3D12_HEAP_DESC {''')
    s = replace(s, '''        unsafe { device.CreateHeap(&desc, &mut native)? };
        let native = native.ok_or(E_POINTER)?;
        let observed_bytes = desc.SizeInBytes;
        let heap = Arc::new(RenderHeap { native, end: stop, observed_bytes });
        crate::diagnostics::memory::RENDER_HEAP_OWNER.acquire(observed_bytes);
        heaps.insert(start, Arc::downgrade(&heap));
        Ok((heap, address - start))''',
                '''        if let Err(error) = unsafe { device.CreateHeap(&desc, &mut native) } {
            trace::HEAP_CREATE_FAILED.acquire(desc.SizeInBytes);
            return Err(error);
        }
        let native = native.ok_or_else(|| {
            trace::HEAP_CREATE_FAILED.acquire(desc.SizeInBytes);
            windows::core::Error::from(E_POINTER)
        })?;
        let observed_bytes = desc.SizeInBytes;
        let heap = Arc::new(RenderHeap { native, end: stop, observed_bytes });
        trace::RENDER_HEAP_OWNER.acquire(observed_bytes);
        trace::HEAP_CREATE.acquire(observed_bytes);
        trace::HEAP_EXPANDED.acquire(observed_bytes.saturating_sub(requested));
        // New-generation placement is serialized with publication. Existing
        // resources and their native heap lifetimes are not changed.
        let resource = publish_after_placement(&mut heaps, start, stop,
            Arc::downgrade(&heap), || place(&heap.native, address - start))
            .inspect_err(|_| trace::HEAP_PLACE_FAILED.acquire(requested))?;
        if replaces { trace::HEAP_REPLACEMENT.acquire(observed_bytes); }
        Ok((heap, resource))''')
    s = replace(s, '''        let (entry, offset) = device.state.render_heaps.acquire(&device.native, address,
            address + allocation.SizeInBytes, allocation.Alignment, renderable)?;
        let heap = entry.native.clone();
        render_heap = Some(entry);
        step = "host placement";
        let mut resource = None;
        unsafe { api.CreatePlacedResource2(&heap, offset, &host, initial, clear.as_ref().map(core::ptr::from_ref),
            (!formats.is_empty()).then_some(formats), &mut resource)? };
        let resource: ID3D12Resource = resource.ok_or(E_POINTER)?;
        unsafe { resource.SetPrivateDataInterface(&IMPORTED_HEAP, &heap)? };''',
                '''        let (entry, resource) = device.state.render_heaps.acquire_and_place(
            &device.native, address, footprint, allocation.Alignment, renderable,
            |heap, offset| {
                step = "host placement";
                let mut resource = None;
                unsafe { api.CreatePlacedResource2(heap, offset, &host, initial, clear.as_ref().map(core::ptr::from_ref),
                    (!formats.is_empty()).then_some(formats), &mut resource)? };
                let resource: ID3D12Resource = resource.ok_or(E_POINTER)?;
                unsafe { resource.SetPrivateDataInterface(&IMPORTED_HEAP, heap)? };
                Ok(resource)
            })?;
        render_heap = Some(entry);''')
    return old, {DIAG: diag, HEAP: s}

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
