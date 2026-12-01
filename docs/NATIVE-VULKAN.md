# Wormhole Native — V00–V08

Status: V01 hardware/CI qualified; V02 core memory mechanisms and narrow heap
subset qualified; V03 direct compiler, wave and image fixtures qualified,
sampler/binary execution pending; V04 implementation pass published, mixed
command replay qualification pending. V00 full source/provenance and
actual title-facing adapter remain open. No change of roadmap without
maintainer approval. See milestone-specific receipts and V04 command docs.

## Approved roadmap

| Milestone | Scope | Exit evidence |
| --- | --- | --- |
| V00 | Architecture and upstream audit | Pinned source/ABI inventory, review of reusable code and provenance, backend boundary |
| V01 | Vulkan foundation | Native device and queues, truthful capability detection, validation, software Vulkan CI |
| V02 | Memory engine | Guest VA mapping, allocations, heaps, aliasing and residency with checked lifetimes |
| V03 | Shader engine | RDNA2 to SPIR-V, shader ABI and independently checked wave semantics |
| V04 | Command translation | Command recording, descriptors, copies, barriers, fences and dispatch |
| V05 | Graphics pipeline | Rasterization, texture/depth state, indirect draws and mesh support |
| V06 | Runtime integration | Xbox-facing provider linked to native Vulkan without PC D3D12 |
| V07 | Title initialization | Private lawfully obtained title execution, actual milestone evidence |
| V08 | Gameplay optimization | Matched frame times, memory, compilation and GPU measurements |

Milestones may overlap to unblock progression. Do not silently substitute another architecture. Preserve the reference backend and reuse valid receipts; prioritize real initialization when a runnable integration exists. No proprietary inputs or private captures in public CI.

## V00 repository baseline (2026-12-01)

Branch: experimental/native-vulkan. Parent: d054ea18c19471700f8f41d867128cb6c6925be7 (perf/tile-heap-pooling).

The existing native/vulkan, develop and main branches were identical at ea8885e7bd147676842fd4853697e75491e50e3e. import/local-runtime was 41 commits ahead of main; import/backing-attribution was 43 ahead. perf/tile-heap-pooling was eight commits ahead of import/backing-attribution and included the intervening residency, submission-alias, deferred backing, first-snapshot, resident-mip and render-heap work. This branch preserves that history without rewriting any existing ref. Local private engine revisions may be newer; no equivalence is asserted.

### Source inventory

TuxBox reference: https://github.com/brcly/TuxBox/tree/6e2c5dab406139014ed3f710151de023519c4265

Reviewed source excerpts at that revision:
- runtime/d3d12/src/lib.rs (blob ba95b2e4ddc2f844affafa37ba1e616cbe3be656): factory ABI and mixed-signature slot dispatch.
- runtime/d3d12/src/device.rs (blob 4fe3251b1d18113c7a6bdb15be38c66e892551a2): Xbox-facing device/child identity, host ID3D12Device proxy, resource/backing and descriptor modules. Host COM objects are not a native Vulkan abstraction.
- runtime/d3d12/Cargo.toml (blob 47870396255f1f30229ee613848822746bde5e8b): Windows-specific graphics and system dependencies; DXBC and xg-layout crates.
- Cargo.toml (blob 1acc7b780fccf9a8e403fa3373afb8898d177d76): provider workspace.

Leonida reference: https://git.tuxy.dev/tuxy/Leonida/src/commit/05b8a67a96c16eb026177cc0d9278a9fba4d7a39
Design: https://git.tuxy.dev/tuxy/Leonida/src/commit/05b8a67a96c16eb026177cc0d9278a9fba4d7a39/docs/d3d12_vulkan.md

The design describes an Xbox COM adapter over Vulkan, command-list IR with record-time versus execution-time descriptor semantics, direct SPIR-V and a shared shader/runtime descriptor and address contract. Upstream documentation reports synthetic GPU tests; title execution and complete coverage are not established by this audit. Its runtime guide identifies runtime/shims/d3d12_vulkan_device.cpp and tools/rdna2spirv.py. Direct file retrieval from both GitHub and mirror failed during this audit; source contents, per-file notices, dependency graph and portability remain unverified. Do not import code or claim upstream tests passed locally on this evidence.

### Reuse decisions (provisional)

- Preserve Xbox-facing ABI and established non-graphics runtime behavior. Separate COM identity/lifetime from backend implementation; do not expose host D3D12 objects through the native backend.
- Reuse backend-neutral XG layout, XMem semantics, budget/scheduler policies and accepted independent fixtures after checking each API and invariant. Reference-specific physical backing, DXGI, DXIL and descriptor translations must be replaced or adapted, not blindly ported.
- Evaluate Leonida shader translator and shader/runtime contract together; descriptor layout, user data, wave size and memory semantics must be versioned. Reuse subject to source and licensing review.
- Use a narrow Linux-native Rust Vulkan core (Ash, Vulkan 1.3); keep Wine/Proton for the initial guest execution path. The eventual PE-to-host Vulkan boundary is not established yet; evaluate Wine Vulkan dispatch versus a purpose-built native bridge in V06, before committing to the integration design.
- Keep GPU capability negotiation explicit. NVIDIA wave32 hardware is not assumed to implement guest wave64 semantics automatically. Do not advertise missing features.
- Keep backend selection explicit; unsupported operations fail visibly rather than silently routing to the reference backend or synthesizing success.

### Licensing

Wormhole new code GPL-3.0-only; TuxBox Apache-2.0 notices must be retained. Leonida root LICENSE is GPLv3 (https://git.tuxy.dev/tuxy/Leonida/src/branch/main/LICENSE); per-file and third-party provenance still needs review. No upstream code copied during V00.

### CI evidence policy

V01 Linux CPU-hosted runner uses Mesa Lavapipe, requires the CPU Vulkan device and the Khronos validation layer, and checks actual Vulkan work. Subsequent synthetic workloads should compare expected bytes/pixels and negative controls. Software Vulkan does not establish NVIDIA correctness, physical VRAM budgets, target frame rate or gameplay. Hardware checks remain separate and explicit. No synthetic evidence is a substitute for title initialization.

### Open V00 blockers

1. Obtain the pinned Leonida source files and runtime build configuration; review implementation and license provenance.
2. Inventory exact private provider, compiler and launcher revisions against published branch; retain existing local receipts, not proprietary materials.
3. Confirm ABI and shader-runtime boundaries before integrating the native backend with the PE guest.
4. Record concrete Vulkan driver capability data for Lavapipe and the RTX 4050 when hardware is available.

V00 is not complete. V01 standalone smoke work is independent of these outstanding source import decisions.
