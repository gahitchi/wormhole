# Wormhole development principles

## Objective
Reach repeatable interactive gameplay on Arch Linux using lawfully supplied local title inputs. Execute compatible CPU instructions directly; preserve the D3D12/Proton reference and develop direct Vulkan as the production target. No proprietary inputs or private captures belong in public source control.

## Engineering rules
1. Functional correctness and broad API coverage precede optimization.
2. Investigate the semantic family behind a failure, not merely its individual call site. Implement general contracts and test valid and invalid variations; do not silently substitute success or whitelist title-specific cases.
3. Reuse qualified TuxBox implementations and shared semantic contracts before replacing them. Keep reference and native backends independently selectable.
4. Maintain a canonical integration baseline, topic changes, reproducible builds and narrowly scoped regression tests. Retain the last working reference installation and its receipts.
5. Favor direct host execution and efficient Rust implementations; add C/C++/assembly where warranted.
6. Measure progress by observable title milestones, not test counts. Distinguish source, synthetic, build, GPU and interactive gameplay evidence.
7. Make launch infrastructure stable, diagnosable and non-destructive. Discover existing inputs, report rejected candidates, preserve caches and avoid needless staging copies.
8. Complete portable implementation and CI before requesting laptop-only verification. Reuse relevant receipts; avoid repeating unrelated tests.
9. Treat memory limits, ownership, synchronization, error propagation and data integrity as correctness requirements.
10. Optimize based on comparable frame-time, memory and correctness measurements after establishing the functional path.

## Gameplay release gate
- Repeatable launch and complete initialization.
- World loading and interactive character control.
- Correct graphics, input, audio and save/load behavior.
- Sustained gameplay without crashes, with bounded memory and stable frame pacing.
- Repeatable operation without developer intervention.

A launcher preflight, successful build, shader compilation, pipeline creation, presentation counter or synthetic control alone does not satisfy this gate. A reference run is not proof of direct Vulkan gameplay. Record exact revision, backend, hardware, workload and limitations for every acceptance result.

## Reuse-first native production architecture
TuxBox is the correctness reference, not the production memory-management architecture. Preserve its verified Xbox API, runtime-service, descriptor, pipeline, resource-layout and shader semantics where source and licensing permit. Prefer shared implementations or explicit backend adapters over independent reconstruction. Preserve provenance and compiler/cache identities; measure compatibility against the strongest available reference, not an arbitrary newest build. Do not copy backend-specific memory duplication or unbounded allocation behavior.
 
Bounded RAM, VRAM and disk use is a functional requirement on the target laptop. Logical reservation must be distinguished from physical residency; prioritize demand-backed allocations, safe retirement, bounded transfers and streaming without dropping live resource contents. Direct Vulkan alone is not evidence of lower memory use.
 
## Current critical path
Reuse the original-resource preflight proven by the reference run in the native observer, retaining read-only mounts and existing provider identities. Recover and qualify the strongest local compiler semantics and reuse them across backends where compatible. Reconcile entire semantic families, implement general residency and validate direct Vulkan against the reference. Measure interactive gameplay and peak working set. Keep private local input paths and runtime logs outside public history.
