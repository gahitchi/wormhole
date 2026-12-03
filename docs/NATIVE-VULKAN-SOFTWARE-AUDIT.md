# Software audit qualification

## Scope and evidence

Baseline: 3b1aed8d082151d85efc332ed73c08f376f2d5ce (V07 optimized
integration plus V02 arena retirement and completed-range recycling).
The recursive Git tree contains 424 tracked files, including 24 native
Vulkan Rust source modules. Inventory is not proof of line-by-line
review or exhaustive security coverage.

This branch reconciles the previously qualified streaming-evidence
changes with the newer V07 observation supervisor, retains observation
versus qualification separation, and makes bounded bulk RPC staging
and reply allocations fallible. It does not change rendering semantics
or the legacy D3D12 backend.

## Independent qualification

The software-audit workflow checks locked release tests and Clippy on
the three self-contained Rust manifests, Python syntax and portable
native/runtime tests, C++ ASan/UBSan pressure tests, the C VA index
oracle, and RustSec advisories for every tracked Cargo.lock. Clippy
warnings are diagnostics, not automatically a failure. Advisory results
do not establish source-code safety. The existing software-memory gate
also executes this branch's native host under software Vulkan validation.

The xdat-helper workspace references an external pinned upstream
runtime/dxbc source not present in the repository; its lockfile is
audited but its build must be qualified with authorized source access.
Do not generate substitute upstream dependencies. Full combined shader
qualification, actual XMem transfer qualification, physical graphics
correctness, actual title startup and gameplay remain separate gates.

## Remaining review and performance work

- V02: fragmentation and capacity policy, actual physical peak memory,
  per-resource limitations and all sparse/placed lifetime paths.
- V03: pinned compiler coverage, translation differential tests, cache
  correctness and real compilation latency.
- V04: command allocation and scheduling, GPU timeline and cross-queue
  synchronization validation, measured throughput.
- V05: graphics and descriptor lifetime, rendering correctness, pipeline
  cache/reuse and resource compatibility.
- V06/V07: trusted local RPC/FFI assumptions, exact provider identity,
  private runtime receipts, process cleanup and error handling.
- V08: compare baseline and tuned builds on the same GPU, inputs and
  driver; capture memory, compilation latency, frame times and errors.

Never interpret a skipped or cancelled gate as a pass. Do not mark the
audit complete until results are reviewed, actionable findings resolved,
and required external/hardware evidence collected. Public receipts
must not contain private inputs, credentials, or proprietary assets.
