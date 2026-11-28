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
