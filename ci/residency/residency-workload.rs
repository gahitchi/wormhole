// SPDX-License-Identifier: GPL-3.0-only
//! Synthetic 35k-texture workload. Only extracted CPU helpers are production
//! code; backing, allocation order, budgets and first-use policy are models.
#![allow(dead_code)]
use std::collections::BTreeSet;
use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

fn lock<T>(v: &Mutex<T>) -> MutexGuard<'_, T> {
    v.lock().unwrap_or_else(|e| e.into_inner())
}

mod flags {
    #![allow(non_camel_case_types)]
    use std::ops::{BitAnd, BitOr};
    #[derive(Clone, Copy)]
    pub struct D3D12_RESOURCE_FLAGS(pub u32);
    // Values match the named D3D12 bits; no Windows ABI is exercised.
    pub const D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET: D3D12_RESOURCE_FLAGS = D3D12_RESOURCE_FLAGS(1);
    pub const D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL: D3D12_RESOURCE_FLAGS = D3D12_RESOURCE_FLAGS(2);
    pub const D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS: D3D12_RESOURCE_FLAGS = D3D12_RESOURCE_FLAGS(4);
    impl BitAnd for D3D12_RESOURCE_FLAGS {
        type Output = Self;
        fn bitand(self, rhs: Self) -> Self { Self(self.0 & rhs.0) }
    }
    impl BitOr for D3D12_RESOURCE_FLAGS {
        type Output = Self;
        fn bitor(self, rhs: Self) -> Self { Self(self.0 | rhs.0) }
    }
}

mod budget;
mod descriptors;
mod mips;
mod attribution {
    include!("attribution.rs");
    #[test]
    fn production_attribution_counts_first_use_and_growth() {
        let mut a = Attribution::default();
        a.add(Place::Unbacked(65536), Place::Card(65536));
        a.add(Place::Unbacked(131072), Place::System(131072));
        a.add(Place::Card(65536), Place::System(196608));
        assert_eq!((a.first_card, a.first_system), (1, 1));
        assert_eq!((a.card_bytes, a.system_bytes), (65536, 131072));
        assert_eq!((a.growth_count, a.growth_bytes), (1, 131072));
    }
}

use descriptors::{DescriptorMap, PlacedView};
use flags::*;
const MIB: u64 = 1 << 20;
const TILE: u64 = 65536;
const N: usize = 35_000;
const FIRST_USE: usize = 16_000;
const RENDER_HEAPS: usize = 577;
const RENDER_BYTES: u64 = 3502 * MIB;
const VRAM: u64 = 6144 * MIB;
const RESERVE: u64 = 1536 * MIB;
const RAM: u64 = 15 * 1024 * MIB;
const GUEST: u64 = 7131 * MIB;

struct Texture { id: usize, bytes: u64 }

fn population() -> Vec<Arc<Texture>> {
    // Deterministic tile sizes, not a title-derived resource trace.
    (0..N).map(|id| Arc::new(Texture {
        id,
        bytes: (1 + ((id as u64 * 11 + 7) % 17)) * TILE,
    })).collect()
}

fn sum<'a>(textures: impl IntoIterator<Item = &'a Arc<Texture>>) -> u64 {
    textures.into_iter().map(|t| t.bytes).sum()
}

fn gather(map: &DescriptorMap<PlacedView<Texture>>, sampled: &[Range<usize>],
          read: &[Range<usize>]) -> (BTreeSet<usize>, BTreeSet<usize>) {
    let (mut reads, mut writes) = (Vec::new(), Vec::new());
    map.gather(sampled, read, &mut reads, &mut writes);
    (reads.iter().map(|t| t.id).collect(), writes.iter().map(|t| t.id).collect())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Snapshot {
    count: usize,
    card: u64,
    system: u64,
    nominal_ram: u64,
}
struct Sim {
    backed: BTreeSet<usize>,
    room: budget::Room,
    card: u64,
    system: u64,
}
impl Sim {
    fn new() -> Self {
        Self {
            backed: BTreeSet::new(),
            room: budget::Room(Some(VRAM - RENDER_BYTES - RESERVE)),
            card: 0,
            system: 0,
        }
    }
    fn back(&mut self, textures: &[Arc<Texture>], ids: impl IntoIterator<Item = usize>) {
        // Deterministic ID order: native production sorts by pointer, so
        // placement split can differ on a real run.
        for id in ids {
            if self.backed.insert(id) {
                let t = &textures[id];
                if self.room.spill(t.bytes, D3D12_RESOURCE_FLAGS(0)) {
                    self.system += t.bytes;
                } else {
                    self.card += t.bytes;
                }
            }
        }
        assert!(self.card + RENDER_BYTES + RESERVE <= VRAM);
        assert_eq!(self.card + self.system,
            self.backed.iter().map(|&id| textures[id].bytes).sum());
    }
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            count: self.backed.len(), card: self.card, system: self.system,
            nominal_ram: GUEST + self.system,
        }
    }
}
fn report(label: &str, snap: Snapshot) {
    println!("RESIDENCY_MODEL case={label} mapped={} card_bytes={} system_bytes={} nominal_ram_bytes={} nominal_ram_over_budget={}",
        snap.count, snap.card, snap.system, snap.nominal_ram, snap.nominal_ram > RAM);
}

#[test]
fn world_loading_full_flush_vs_first_use_and_full_heap() {
    let textures = population();
    let map = DescriptorMap::<PlacedView<Texture>>::default();
    for t in &textures {
        map.set(t.id, Some(t), false);
    }
    // Exercise duplicate and overlapping ranges in the actual gather path.
    let start = Instant::now();
    let (needed, writes) = gather(&map, &[], &[0..FIRST_USE, 0..FIRST_USE, 4000..12000]);
    let narrow_ns = start.elapsed().as_nanos();
    assert_eq!(needed.len(), FIRST_USE);
    assert!(writes.is_empty());
    assert_eq!(needed.iter().copied().collect::<Vec<_>>(), (0..FIRST_USE).collect::<Vec<_>>());
    let start = Instant::now();
    let (all, writes) = gather(&map, &[0..N, 0..N], &[]);
    let broad_ns = start.elapsed().as_nanos();
    assert_eq!(all.len(), N);
    assert!(writes.is_empty());

    // Baseline models the initial all-live cache flush observed in source.
    let mut baseline = Sim::new();
    baseline.back(&textures, 0..N);
    report("all_live_flush", baseline.snapshot());

    // Hypothetical policy only: no initial backing until a named use.
    // No claim that this is safe for held GPU work or cache publication.
    let mut deferred = Sim::new();
    report("deferred_initial_flush", deferred.snapshot());
    deferred.back(&textures, needed.iter().copied());
    let narrow = deferred.snapshot();
    report("deferred_narrow_submit", narrow);
    assert_eq!(narrow.count, FIRST_USE);
    assert_eq!(narrow.card + narrow.system, sum(&textures[..FIRST_USE]));
    assert!(narrow.system < baseline.system);
    assert_eq!(baseline.card + baseline.system - narrow.card - narrow.system,
        sum(&textures[FIRST_USE..]));

    // No second allocation for an already resident image.
    deferred.back(&textures, needed.iter().copied());
    assert_eq!(deferred.snapshot(), narrow);

    // Direct indexing can still gather every descriptor: the hypothetical
    // flush change does not solve this case by itself.
    deferred.back(&textures, all.iter().copied());
    report("deferred_full_heap_submit", deferred.snapshot());
    assert_eq!(deferred.snapshot(), baseline.snapshot());
    println!("GATHER_TIMING_INFO narrow_ns={narrow_ns} broad_ns={broad_ns}");
    println!("MODEL_INPUTS textures={N} first_use={FIRST_USE} render_heaps={RENDER_HEAPS} render_bytes={RENDER_BYTES} vram_bytes={VRAM} reserve_bytes={RESERVE} guest_bytes={GUEST} nominal_ram_budget={RAM}");
}

#[test]
fn descriptor_lifetime_and_write_classification() {
    let textures = population();
    let map = DescriptorMap::<PlacedView<Texture>>::default();
    map.set(10, Some(&textures[0]), false);
    map.set(11, Some(&textures[0]), false); // alias
    map.set(12, Some(&textures[1]), true);
    let expired = Arc::new(Texture { id: N, bytes: TILE });
    map.set(13, Some(&expired), false);
    drop(expired);
    let (reads, writes) = gather(&map, &[10..12], &[11..14]);
    assert_eq!(reads, BTreeSet::from([0, 1]));
    assert!(writes.is_empty());
    let (reads, writes) = gather(&map, &[10..14], &[11..14]);
    assert_eq!(reads, BTreeSet::from([0]));
    assert_eq!(writes, BTreeSet::from([1]));
    map.set(12, None, false);
    let (_, writes) = gather(&map, &[10..14], &[]);
    assert!(writes.is_empty());
}

#[test]
fn spill_boundaries_and_gpu_writable_resources() {
    let mut room = budget::Room(Some(2 * TILE));
    assert!(!room.spill(2 * TILE, D3D12_RESOURCE_FLAGS(0)));
    assert!(room.spill(TILE, D3D12_RESOURCE_FLAGS(0)));
    for flags in [D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                  D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
                  D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS] {
        assert!(!room.spill(TILE, flags));
    }
    let mut unlimited = budget::Room(None);
    assert!(!unlimited.spill(u64::MAX, D3D12_RESOURCE_FLAGS(0)));
}

#[test]
fn partial_mip_boundary() {
    // Source's single-chain helper preserves at least the smallest level.
    let ends = [16 * TILE, 4 * TILE, TILE];
    for (available, expected) in [(0, 2), (TILE, 2), (4 * TILE - 1, 2),
                                  (4 * TILE, 1), (16 * TILE - 1, 1), (16 * TILE, 0)] {
        assert_eq!(mips::first_held(ends.into_iter(), available), expected);
    }
}
