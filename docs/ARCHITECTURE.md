# Architecture

## Current reference architecture

TuxBox uses high-level compatibility: native x86-64 guest execution, Windows PE loading through Wine/Proton on Linux, Rust Xbox API providers, RDNA2-to-HLSL translation, DXC/DXIL and desktop D3D12 through vkd3d-proton. This is the intended initial reference path; no runtime source is present in this bootstrap.

## Target direction

- Native guest CPU execution, with exact compatibility handling for unsupported instructions.
- Rust-first ABI, memory ownership and scheduling.
- Shared backing and bounded resource budgets; no unsafe zero-copy substitutions.
- Resource-specific GPU dependency tracking.
- Validated shader and pipeline caches.
- Direct SPIR-V and Vulkan prototypes evaluated against the reference backend, without removing that backend prematurely.

## Performance evidence

Compare matching workloads and hardware, report frame-time percentiles, CPU time, memory pressure, shader compilation latency, GPU execution and sustained correctness. Do not equate synthetic speedups to retail gameplay.
