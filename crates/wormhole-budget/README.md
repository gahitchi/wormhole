# Wormhole resource budget

An independent Rust admission ledger for a byte ceiling and concurrent job slots. Designed for compilation workers and memory-intensive operations before ownership is integrated into the provider. No dependencies; no heap allocation in the reservation path. The ledger uses one short mutex-protected transaction per admission, limit update and release. It does not wait for capacity, but the mutex may contend.

A lease is non-cloneable and releases both counters on Drop. Callers must acquire before allocating or enqueuing expensive work, and retain the lease through completion or safe retirement. A deliberately leaked lease retains its quota. Shrinking limits does not revoke live leases; it denies further work until the outstanding reservations fit.

Ceilings are caller-supplied accounting limits, not OS/GPU allocation guarantees. Do not mix sampled free-memory headroom with total live reservations without a defined accounting policy. Linux pressure sampling, VRAM and runtime integration remain separate. No claim of measured speedup.

Run:

```sh
cargo +1.85.1 test --locked --offline --release --manifest-path crates/wormhole-budget/Cargo.toml
```

Tests exercise exact boundaries, overflow, dynamic limits, unwind, simultaneous admission and repeated concurrent reuse. CI verifies the implementation on the pinned Rust compiler.

## Adaptive compilation admission

The scheduler module shares the same ledger for foreground and background compilation. Background jobs leave configurable byte and job headroom for foreground work. Unknown pressure samples close admission; decreases apply immediately; increases require a configured number of consecutive valid samples and use the minimum observed ceiling. The monitor must provide total outstanding-reservation ceilings, enforce freshness and serialize observations in chronological order.

Owned permits transfer to an existing worker and automatically release when dropped. Acquire before cloning shader inputs or queueing expensive work. The scheduler has no internal queue, no thread creation, no callback under lock and no polling. It does not implement a worker pool, GPU completion tracking or automatic pressure sampling. The separate single-flight module handles request coalescing. Existing work is not preempted by a budget decrease. Priority reserves cannot guarantee an admission for jobs larger than the reserve.

The new native tests cover pressure transitions, mixed ceilings, priority headroom, worker ownership and concurrent admission. No integration into TuxBox or measured latency claim yet.

## Single-flight compilation

The singleflight module coalesces overlapping requests for the same caller-provided 32-byte canonical digest. Every result-affecting field must be represented in that digest, including compiler, options, layout, device and driver scope. Distinct in-flight keys are bounded, and the same adaptive budget is charged once per producer. Followers may poll or wait with a timeout; dropping a producer publishes abandonment and releases its reservation. Errors are shared, not silently replaced with success. Results use shared immutable ownership rather than copying the output.

This is not a persistent or completed-result cache. New requests after completion start a fresh generation. Cache publication must precede flight retirement in future integration. The registry does not enforce key correctness or estimate accuracy. Result residency is separately accounted by callers; followers and externally retained results are not memory-budgeted here. Foreground joins do not promote already queued background producers. Do not block a worker needed by the producer, wait recursively on the same key, or hold resource locks while waiting. Explicit driver/GPU completion ownership and the actual compiler integration are still pending.

## Linux persistent compilation cache

The Linux-only disk_cache module stores a complete, versioned record (identity, length, CRC32C and payload) using an atomic same-directory rename. A single cooperating process owns each directory through flock. A startup index bounds logical resident record bytes and entry count, and maintains in-process LRU; indexed misses avoid file I/O, hits read one file, and neither hits nor misses write metadata to disk. Startup recency is rebuilt from directory enumeration, not persisted. Writes are serialized, but payload reads run outside the index mutex. The CRC32C implementation uses runtime-detected SSE4.2 on compatible x86-64 hosts with a portable fallback.

Cache directories must be trusted, private to cooperating processes, and on a local Linux filesystem with normal rename/flock semantics. CRC32C is corruption detection, not authentication. Callers must compute a complete canonical cryptographic identity and validate artifact semantics. The cache does not use synchronous flushes: an interrupted/power-loss write can be lost or rejected. Logical resident limits exclude filesystem metadata, one staged record, concurrently open unlinked files, in-memory metadata and loaded result buffers. The caller must budget those separately. No actual title shader cache, cross-process sharing, driver compatibility key or measured gameplay speedup is established yet. Cache failure should fall back to compilation.

Tests cover restart, owner contention, eviction, replacement, malformed records, checksum vectors, concurrent publication and reads. This module is independent of singleflight; the eventual integration must look up before acquiring a producer, recheck after acquiring, and publish before releasing producer ownership.

## Unified compilation path

The Linux compiler module connects adaptive admission, single-flight ownership, semantic validation and the disk cache. The admitted producer reads the cache or invokes a lazy compile closure. Followers get a handle without compiling, reading the cache or reserving the producer's quota again. Successful output is validated before publication, and publication precedes flight retirement. Compiler errors and invalid output are never persisted. Cache I/O errors fall back to compilation or preserve a successful artifact. Atomic relaxed counters provide observational metrics.

Cache hits deliberately require a reservation too, to bound concurrent cache reads. The estimate must cover all temporary resources; individual cache reads are capped by it. Retained output capacity is charged to a separate configurable residency ledger. No actual title compiler, GPU object ownership, canonical-key builder, worker executor, or measured hardware speedup is implemented by this orchestration layer. Callers must never block a worker needed by a producer. The tests use synthetic artifacts, not game data.

## Retained artifact accounting

The compiler now requires explicit resident byte and object limits. These are separate from temporary admission ceilings; partition the combined budget conservatively. Cache reads reject records exceeding the admitted estimate before allocating their payload. Returned compiler buffers exceeding the estimate are rejected (the compiler callback itself must honor its resource contract). Successful retained buffers charge their Vec capacity, at least one byte, and one object slot until their final shared result reference disappears. The temporary reservation overlaps the resident charge during publication; no interval leaves a successful buffer unaccounted. A residency denial produces a retryable failure, never an untracked result. A successful artifact may already have been saved to the disk cache before residency denial.

This is logical accounting, not an allocator or physical-memory guarantee. Allocator overhead, error values, flight/follower objects, driver resources and copies made by callers are excluded. The cache's read allocation can have allocator overhead beyond its requested capacity. No changes to the existing TuxBox launcher or local runtime are implied.
