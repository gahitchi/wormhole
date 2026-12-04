# V07 general engine — correctness before optimization

## Decision and baseline

The user approves replacing reactive title-profile development with a general,
correctness-first implementation. This is a workstream within the approved
V00–V08 roadmap: V07 integration and correctness first, V08 optimization
after correctness. Preserve the existing D3D12 backend.

Branch from b02f25de9e01b4d4455162490c489636f31e96e2, the reported
hardware-qualified microtile metadata checkpoint. The later uncompiled
microtile execution commits remain on v07/slot25-microtile-candidate and
are not silently admitted. All existing receipts remain immutable.

## Architecture

Decode ABI -> canonical resource/pipeline/command representation ->
semantic validation -> capability-based Vulkan lowering -> lifetime and
synchronization tracking -> execution -> readback/presentation evidence.

Keep the ABI-specific decoding separate from native capability policy.
Format support tables and explicit capability checks are legitimate;
exact-title-dimension, shader fingerprint and flag-combination admission
must not be the normal implementation strategy. Unknown ABI fields and
unsupported semantics must remain fail-closed. No fabricated success or
shader substitution.

## Work packages

| Package | Scope | Qualification gate |
| --- | --- | --- |
| G1 | Resource descriptions, format registry, usage derivation, native/guest backing separation, memory requirements and subresources | Cross-product valid/invalid tests, exact allocation, lifecycle and GPU byte roundtrip |
| G2 | XG layout computation and transfer planning; coherent CPU/GPU ownership, buffers and tiled images | Independent swizzle oracles, partial extents, padding, alias/lifetime and transfer tests |
| G3 | Root signature and shader-stage interface representation, RDNA2 translation and binding | Instruction and stage-link tests, SPIR-V validation, physical shader outputs |
| G4 | Graphics pipeline stream parsing, canonical pipeline state, vertex inputs, render/depth/blend state and native pipeline creation | State matrix, real draws, pixel/depth comparisons; no fingerprint admission |
| G5 | Command recording, resource transitions, queue ordering, descriptors and execution | Mixed command and synchronization controls, resource lifetime and negative tests |
| G6 | Serialized pipeline reconstruction, runtime integration and title initialization | Original controls plus real title diagnostics, first actual presentation and eventually gameplay |
| V08 | Profile, cache, batch, reduce barriers/transfers and memory overhead | Measure performance against the correctness baseline; preserve output and regressions |

G3/G4 can proceed in parallel with G1/G2. Serialized slot 57 remains
important; fallback slot 86 streams are an alternative path, not proof
that serialized objects may be ignored.

## First implemented increment

491498a: reusable typed-plane usage derivation from the existing 37-format
registry and a CPU-side matrix across five extents and two usage classes.
076997a: integrate the semantic contract into shared native image allocation
and creation, retaining Vulkan format-feature and image-limit validation.
5df5533 and 3eae2d7: generalize guest native-owned typed 2D admission and
state validation while preserving resolve behavior and exact Xbox flags.
36119a7: a 16-case guest allocation/creation/transfer control spanning four
formats, two usage classes and two odd extents; invalid flags are tested.

Scope is single-mip, single-layer, single-sample, UNKNOWN-layout native-owned
sampled and storage resources using ordinary flag values. A8, depth, MSAA,
render targets and explicit Xbox layouts retain existing paths. Shader
execution is not established by image allocation or byte roundtrip.
No new physical or CI results yet.

## Execution policy

- Complete cohesive implementation packages offline; do not require a
  laptop run after every small source change.
- Compile and run unit/integration suites before batching hardware tests.
- Run the existing qualified controls as regressions; keep host, provider,
  compiler and runtime identities in receipts.
- Distinguish invalid inputs, legal but unsupported device capabilities,
  incomplete implementation, and runtime failures.
- Capture metadata and synthetic tests; do not publish proprietary assets.
- No title launch until broad resource and graphics pipeline qualification
  is ready, unless specifically needed for an unresolved ABI contract.
- Start with conservative barriers, synchronous execution and bounded
  copies where necessary, not fabricated behavior. Never implement
  unsupported functionality by returning S_OK. Optimize only with evidence.
