# 0012 — Submission alias diagnostic index

This lossless optimization replaces the pairwise writable-texture diagnostic scan with an interval index over the writers for large batches. For at most eight writers or an index allocation failure it uses the original predicate. It does not change the texture set, GPU access, waits, uploads or writeback. The eight-writer crossover is an initial engineering choice, not a measured optimum.

CI reconstructs the exact 0010 candidate, reruns the small 0011 host regression suite, applies the anchored transformation, executes the production helper against a reference predicate (2,048 generated scenarios, touching intervals, maximum addresses and repeated identities), benchmarks a 35k-texture no-alias scenario in five paired runs, and typechecks the provider. Timing is informational; no performance claim about real game execution. No DLL or hardware qualification is implied.

This is not the deferred-flush implementation. That remains gated on a held-work GPU synchronization fixture, including descriptor updates and alias publication. Preserve all prior accepted receipts. No title files required.

## Whole-system optimization backlog

Prioritize actual loading blockers, then gameplay performance. Measure every change against an identical baseline and retain correctness controls.
- Memory: first-use backing, descriptor reach, render heap ownership, bounded staging, lossless deduplication, eviction only with fence/content proof.
- GPU submission: interval indexes, fewer redundant descriptor operations, cross-queue waits, allocation churn.
- Shader/PSO: cache identity, replay failures, warm/cold throughput, bounded concurrency, separate compiler-correctness changes.
- CPU: profiles before SIMD or parallelization; minimize copying, lock hold times, allocation and needless repeated scans.
- I/O and disk: preserve cache identities, bound duplicate storage, verify receipt dependencies before cleanup.
- GPU execution: real RTX 4050 fixtures for sparse mappings, fences, aliasing, residency and system-memory sampling; no title launch required.
- Correctness: preserve exact texels and guest visibility, avoid dummy resources or skipped work as speedups.
- End-to-end: when game launch is available, compare menu-to-world progression, loading times, peak RAM/VRAM, frame times and failures under the same seed and system conditions.

Do not infer actual savings from modeled bytes or hosted CPU timings. A production change needs the relevant hardware checks before promotion.
