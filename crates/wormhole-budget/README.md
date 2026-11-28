# Wormhole resource budget

An independent Rust admission ledger for a byte ceiling and concurrent job slots. Designed for compilation workers and memory-intensive operations before ownership is integrated into the provider. No dependencies; no heap allocation in the reservation path. The ledger uses one short mutex-protected transaction per admission, limit update and release. It does not wait for capacity, but the mutex may contend.

A lease is non-cloneable and releases both counters on Drop. Callers must acquire before allocating or enqueuing expensive work, and retain the lease through completion or safe retirement. A deliberately leaked lease retains its quota. Shrinking limits does not revoke live leases; it denies further work until the outstanding reservations fit.

Ceilings are caller-supplied accounting limits, not OS/GPU allocation guarantees. Do not mix sampled free-memory headroom with total live reservations without a defined accounting policy. Linux pressure sampling, VRAM and runtime integration remain separate. No claim of measured speedup.

Run:

```sh
cargo +1.85.1 test --locked --offline --release --manifest-path crates/wormhole-budget/Cargo.toml
```

Tests exercise exact boundaries, overflow, dynamic limits, unwind, simultaneous admission and repeated concurrent reuse. CI verifies the implementation on the pinned Rust compiler.
