# Wormhole — V07 execution roadmap (2026-12-03)

This refines the approved V00–V08 roadmap; D3D12 remains intact. No proprietary
game files, captures, translated shader packages or private runtime logs belong
in this repository.

## Baselines

- Published base: 38c0d16a5394d6c42eaccb55de934711660fcd00.
- Laptop-qualified local revision: 2f876ffbf6c9bdc5edef568f20da338b04283b49
  (not available from GitHub at the time of this document).
- User-provided receipt: 42/42 native and guest compute PSOs, 6/6 graphics
  PSOs, zero reported driver rejections and validation errors. The title still
  exits at a breakpoint before any dispatch or present. This is creation
  evidence, not execution evidence.
- Published CI baseline: Native Vulkan Fast passed; MVP Consolidation failed.

## Critical path

| Stage | Work | Acceptance |
| --- | --- | --- |
| C0 | Reconcile local source-only patch chain against published base | Exact source hashes and clean integration; preserve accepted local receipts |
| C1 | Typed descriptor plans, physical table resolution, immutable snapshots, static samplers | No aliasing between register classes; complete live resource resolution; reject stale/missing bindings; GPU lifetime pins |
| C2 | Real sampled/storage image views, mip/array subresources, XG backing and coherent transfers | Correct format and subresource, no invented image data; visibility and copy dependencies |
| C3 | Native compute descriptor writes and dispatch; actual pipeline handle lookup | All supported commands validate limits and record real Vulkan dispatch; no fallback/no-op success |
| C4 | Integrate compute, graphics, barriers, queues, lifetime and presentation | Ordered submissions, correct transitions and dependencies; preserve verified graphics path |
| C5 | Source review and CI consolidation; first-failure evidence | Clean build/test, actionable failure records; no new known regressions |
| C6 | Consolidated NVIDIA laptop acceptance | Launch title, collect first exception and command evidence; require actual dispatch, draw and presented output before claiming a frame |
| C7 | V07 parity and stability | Reach earlier launcher splash/artwork checkpoint, then interactive title state; preserve logs and reproducibility |
| V08 | Profile gameplay and optimize CPU/GPU/memory/cache/scheduling | Measured performance and correctness on real hardware, no invented FPS targets |

C1–C5 can proceed without the laptop; C0 needs the full local source export to
finish exact reconciliation, and C6–V08 need the physical system for acceptance.
A title breakpoint can precede command recording, so execution infrastructure
alone is not proof of title progress. Investigate the first failed call or
assertion using retained evidence; do not bypass title assertions.

## Remote implementation scope

The initial C1 module is a pure Rust descriptor planning and snapshot contract.
It is compiled into the crate but not yet connected to the retail compute RPC
or Vulkan descriptor writes. Snapshot resource IDs are not ownership pins.
The physical mapping producer, session-locked resolution and timeline retirement
must be wired before real dispatch. Storage image format must be verified
against the actual view (do not assume every translated RGBA32F declaration
matches the game's backing). Uniform buffer alignment and range limits come
from the actual device. Static samplers must use verified root metadata.

## C1 acceptance update (2026-12-03)

- Descriptor Contract CI at 0ed5cba37796afbf820bc63bbb0f48a57784eafa: passed, including original software-Vulkan dispatch and readback (run 47008495011).
- Laptop runner output supplied by the user: qualified checkpoint, isolated remote import, unit tests, native host typecheck, RTX 4050 descriptor dispatch/readback all passed.
- Physical acceptance covers the independent descriptor fixture, not a title dispatch. The combined source/diagnostics archive has been generated locally but is not yet reviewed or reconciled with GitHub.
- Next: inspect the source-only handoff and bounded last-run API diagnostics; resolve the pre-dispatch breakpoint and wire live descriptor/texture binding into the actual persistent runtime. Preserve original title packages locally.
