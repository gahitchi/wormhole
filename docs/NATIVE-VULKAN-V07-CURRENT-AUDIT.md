# V07 current-tree software audit — 2026-12-03

Audit parent: d4e29c56ce87c56d5e3e2deaf1e216aeafcd79a1. Recursive inventory: 514 tracked blobs, 30 entries under native Rust src, 16 native Vulkan workflows and four Cargo.lock files. Approximately 1.74 MB of native source/tools/fixtures under src, guest and tools/native-vulkan (including tests and helper sources). This is a whole-subsystem evidence and boundary audit with targeted code review, not exhaustive line-by-line formal verification. No reference/TuxBox source edits. The exact physical qualification revision 44efa0be and pinned observer 200a164 are preserved.

## Evidence at intake

- 47172289772 cancelled during dependency installation; not a pass.
- 47173045835 and 47174258450 passed all hosted timestamp jobs; later runs include the alias tests. These run native host software Vulkan controls and compile the production provider, but prior to this audit did not execute its guest timestamp interface.
- Latest recorded physical qualification 44efa0be passed 132 portable tests and consolidated synthetic workloads; raw local evidence unavailable. Actual retail timestamp control and actual title XMem transfer are not verified. Native title frame 0 stop remains slot 18, RVA 0x24841ac.
- Existing broad audit was triggered only on earlier performance branches. New code was not covered by that exact revision. Re-enable broad audit on this branch: locked release tests, Clippy, Python suite, ASan/UBSan, RustSec every lockfile. Existing integration tests are read-only; reference development stays frozen.

## Findings and disposition

| ID | Area | Severity | Finding / status |
|---|---|---|---|
| A01 | CI/ABI | High | Production DLL guest timestamp path was compile-only; old fast CI links the separate fixture provider. Add real Wine base ABI execution with lavapipe. Retail factory's discrete-heap requirement stays unchanged. |
| A02 | V04 queue | Medium | Verified base Xbox queue slots 16/17 were not wired although shared queue methods exist for retail slots 18/19. Route both via shared Queue helpers; test direct and compute base queues, frequency/calibration and query/direct-address results. |
| A03 | V02/V04 | High | Deferred external timestamp resolves could outlive guest mapping identity across a fence wait, unlike already-refused deferred XMem copies. Fail closed before snapshotting until a generation/lease contract is proven. Native deferred lists unchanged. |
| A04 | V04 | Medium | Guest query readback repeated-result equality alone can accept two zero results. Require nonzero in the fixture, matching native address control. |
| A05 | V04/V02 | High | Segmented external copy dependencies validate projection and host segments, not atomic entire submission. A later error can occur after earlier segments retire; fatal fail-closed, no rollback. Add whole-order preflight/control and bounded segmentation tests before extension. |
| A06 | V04 | Medium | Timestamp counter width and calibration domain do not prove monotonic extension. Vulkan query ticks are native; wrapping needs a justified contract and bounded observation, not a guessed epoch. Keep open. |
| A07 | V03 | High | Compiler dependency provenance and external authorized source unavailable on laptop; no full shader corpus or actual retail mesh/compute execution acceptance. Independent source checks and synthetic controls can continue, external compiler build and real shader qualification cannot be claimed. |
| A08 | V05 | High | Retail pipeline creation receipts are not draw correctness. Native general graphics, descriptor binding and ray-tracing coverage remain incomplete. Review existing bounded interface admission and negative tests; physical retail render acceptance pending. |
| A09 | V06/V07 | High | Actual platform and XMem service interoperability incomplete. Do not fabricate identity, privileges, or authorization; no access to private runtime inputs during offline audit. |
| A10 | V08 | Medium | No comparable real gameplay measurements; optimized branch tested synthetic workloads only. Defer performance claims until first frame and gameplay. |
| A11 | V00 | Medium | Public default branch bootstrap documentation stale; license closure and imported dependency notices require review before distributing binaries. Preserve private receipts and branch separation. |

## Whole subsystem matrix

V00: provenance, licensing, dependency lockfiles and public/private boundary; no external blocked-source retrieval. V01: native Vulkan loader, device/queue selection, feature negotiation, validation, synchronization foundation; rerun software and existing physical receipts unchanged. V02: memory allocation, checked sizes, budget, sparse/tile residency, VA index, guest backing, invalidation and mapping; prioritize projection safety, staged visibility and deferred lifetime; physical pressure/actual XMem still open. V03: container parsing, root/descriptor layout, shader compiler bridge and cache validation; independent parser tests, compiler pin review, no speculative title shader assumptions. V04: ordered packet bounds, queue/fence lifetime, async retirement, query recording and calibration, external dependencies; actual production PE regression added. V05: texture/graphics/raster state, descriptors, XG, pipeline lifetimes, BVH; software negatives and focused review feasible, physical title graphics not. V06: PE exports/imports, RPC framing, fail-closed feature negotiation, launch supervision and exact bundle verification; preserve isolated paths. V07: pinned launch observer and real title admission; no laptop means no first frame result. V08: measure matched native reference workloads after correctness, no gameplay optimization claims.

## Offline critical path

1. Review exact new CI including broad Rust/Clippy/Python/sanitizer/advisory output and production base Wine test; fix failures, record actual logs.
2. Strengthen ordered segment validation and lifetime tests, including malformed/stale query and deferred fences; reject unsupported external consumer profiles explicitly.
3. Review retail descriptor and typed compute/pipeline limits, resource retirement, cache identities and bounded allocation failures. Only implement verified ABI semantics.
4. Qualify integrated software changes against actual production DLL wherever base ABI permits; do not use fixture-provider passes as production evidence. Expand synthetic independent regression for shader/container parsers, XG and ray tracing.
5. Keep original hardware-qualified observer branch and binaries untouched. New binary must have fresh qualification before title admission.

Hardware gates: corrected retail timestamp control (six queues); exact physical bundle with retained receipts; repeat structured SRV checks; authorized title observation; actual XMem transfer, rendering, loading and interactive gameplay; matched performance. No game assets or private logs in public repo. Security scan of every line and every dependency, physical acceptance, and external compiler qualification are not complete. This audit is an evidence-led technical pass, not a formal safety certification.

## Consolidated pass: ordered dependencies and host ABI

Prior audit 47177156208 (7/7 jobs) and production Wine gate 47177156380 completed successfully. RustSec scanned all four lockfiles; Clippy diagnostics included 88 library warnings. Whole-sequence read-only opcode 86 validates only timestamp writes/resolves, copies and global barriers with shared native planning, including ranges, overlap, written-query dependencies and cumulative budgets, before any segmented upload/writeback. Guest reuses the packet and waits for an outstanding queue ticket before visibility operations. Native and async ordered wire record allocations are fallible. New production Wine fixture uses independent synthetic scattered XMem backing, two mirrors of the same range, eight real GPU timestamps, dependent copy, guard bytes and write notifications. Mixed base backed copies are admitted for recording only with access/writeback profile; execution still requires timestamp dependency gate. Tests distinguish read-only preflight from real submission, and check unchanged timeline/query state. FFI Safety sections document real caller contracts; not a claim that arbitrary invalid pointers are safe. GPU/device loss, concurrent guest remapping and OS writeback failures cannot be rolled back across segments; external CPU access must be synchronized. No real title XMem or discrete retail device qualification implied.
