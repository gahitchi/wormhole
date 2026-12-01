# V00–V08 implementation pass

This document supplements, not replaces, the approved roadmap in NATIVE-VULKAN.md.
All code is GPL-3.0-only unless existing notices say otherwise. No upstream
Leonida implementation or proprietary title material has been copied. The
pinned Leonida source retrieval is still blocked; the exact private provider
inventory and full Xbox ABI review remain open V00 work.

## Milestone coverage and exit criteria

| Stage | Implemented foundation | Outstanding exit evidence |
| --- | --- | --- |
| V00 | Recorded source boundaries, baseline provenance, fixed wire ABI and fail-closed scope | Pinned Leonida source review; exact local provider inventory; real Xbox ABI and licensing audit |
| V01 | Vulkan 1.3 device/queue, required feature query, validation, timeline semaphore, command pool, software Vulkan CI | Hardware feature inventory and smoke on RTX 4050 |
| V02 | Checked non-reused synthetic VA, alias/subrange/lifetime and resident-budget model; real VkBuffer and VkDeviceMemory per resident backing | Real Xbox heap semantics, address ABI, physical suballocation, sparse/noncoherent memory, paging and dynamic residency |
| V03 | Genuine narrowly decoded GFX10 scalar add and end-program to directly emitted SPIR-V; independent LLVM encoding and SPIRV-Tools checks | General RDNA2 decoding, SCC/register/wave/EXEC semantics, control flow, vector/texture/atomic operations, actual Xbox shader ABI |
| V04 | Validated versioned packet, real fill/copy/dispatch/draw, immutable descriptor sets, conservative synchronization2 barriers and timeline completion | Full command-list API, root signatures, descriptors, resource states, multiple queues, indirect work and precise hazards |
| V05 | Dynamic rendering, real triangle rasterization, RGBA8 image layout transitions and pixel readback, reusable pipeline | Texture/sampler and depth/stencil pipelines, geometry/tessellation/mesh/indirect/present/swapchain and format coverage |
| V06 | Rust backend interface, CPU oracle, independent C wire producer, PE/Wine file-transport test (separate CI job) | Real Xbox COM/vtable adapter, PE-to-host Vulkan boundary, integration with Wormhole provider; no PC D3D12 calls in fixture renderer |
| V07 | Synthetic initialization and private receipt harness with replaceable paths, SHA checks, explicit native adapter attestation and ordered observation protocol | Real integrated adapter, lawful local title, actual initialization milestones and independent evidence |
| V08 | Measured synthetic execution time, actual allocation bytes, explicit pipeline reuse, repeat samples and immutable identities | Hardware VRAM/time measurements, persistent cache identity, queue overlap, streaming and real gameplay profiling |

These are code foundations, not claims that the milestone exit criteria are
complete. In particular, the fixture bridge is not a replacement for the
actual Xbox ABI. The two-instruction scalar program has a deliberately
synthetic scalar-per-workgroup input/output contract and ignores unobservable
SCC; it does not claim wave64 emulation or arbitrary shader support.

## Build and run

From repository root, install Vulkan loader, validation layers, Mesa Lavapipe,
SPIRV-Tools, glslangValidator, LLVM and a C compiler. On Arch Linux package
names include vulkan-icd-loader, vulkan-validation-layers, vulkan-swrast,
spirv-tools, glslang, llvm and base-devel; use the actual NVIDIA ICD for the
hardware check. CI pins Rust 1.85.1 and the committed Cargo.lock is copied from the successful foundation workflow's generated dependency resolution.

```sh
cd crates/wormhole-vulkan
test -f Cargo.lock
cargo +1.85.1 test --locked
cargo +1.85.1 build --locked
D="$(mktemp -d)"
target/debug/wormhole-vulkan --emit-spirv "$D"
spirv-val --target-env vulkan1.3 "$D/add5.spv"
spirv-val --target-env vulkan1.3 "$D/sub1.spv"
glslangValidator -V --target-env vulkan1.3 fixtures/fullscreen.vert -o "$D/fullscreen.vert.spv"
glslangValidator -V --target-env vulkan1.3 fixtures/solid.frag -o "$D/solid.frag.spv"
cc -std=c11 -Wall -Wextra -Werror fixtures/guest.c -o "$D/guest"
"$D/guest" "$D/guest.wh"
target/debug/wormhole-vulkan --write-fixture "$D/rust.wh"
cmp "$D/guest.wh" "$D/rust.wh"
python3 ../../tools/native-vulkan/run.py synthetic --binary target/debug/wormhole-vulkan \
  --shader-dir "$D" --wire "$D/guest.wh" --repeat 3 --out "$D/receipts"
cat "$D/receipts/receipt.json"
```

Set WORMHOLE_REQUIRE_CPU=1 and VK_DRIVER_FILES to the Lavapipe ICD only
for software testing. Unset those overrides for hardware and confirm selected
device explicitly; this does not need a title executable. Public CI never runs
an untrusted job on a private self-hosted laptop runner.

## Wire ABI v1

Little-endian u32 magic 0x57484f4c, version 1, record count; each record is
eight u32 values (opcode,a,b,c,d,e,f,g). Unused fields must be zero.
Handles are synthetic packet-local nonzero IDs; bytes are 4-aligned, bounded
to one mapping. Max 256 records, 16 MiB committed logical backing and total
readback, 128 MiB explicit Vulkan allocations. All topology changes precede
execution; all reads follow execution.

| Opcode | Arguments |
| --- | --- |
| 1 allocate | a handle, b size |
| 2 alias | a new handle, b source handle, c offset, d size |
| 3 residency | a handle, b 0/1 |
| 4 unmap | a handle |
| 10 fill | a handle, b offset, c size, d u32 value |
| 11 copy | a source handle, b source offset, c destination handle, d destination offset, e size |
| 12 dispatch | a handle, b offset, c size, d RDNA2 scalar add word, e end-program word |
| 13 draw | a destination handle, b offset, c width, d height, e packed RGBA8 |
| 20 readback | a handle, b offset, c size |

Reference oracle verifies every readback byte; fixed fixture independently
expects 64 words of 3, 64 words of 7, and 64 green RGBA pixels.
Three compute dispatches share two pipeline objects. A third graphics pipeline
is built once. CI mutates fragment output to red and requires actual mismatch.
Logical bytes and VkDeviceMemory allocation bytes are separate; neither is a
measurement of physical VRAM residency. Timing includes fixture resource
creation, recording, submit, wait and readback; it is not frame time or FPS.

## Private V07 interface

The sample config under tools/native-vulkan is intentionally non-launchable
until real V06 adapter evidence is available. Replace paths and hashes in a
private copy outside the repository. The launcher must accept the explicit
adapter and title arguments; its future instrumentation must emit ordered
native events for adapter_attached, device_ready, first_submit, first_present,
and optionally gameplay. The harness records observations separately from
verification. It cannot certify actual gameplay from marker strings or a
caller-supplied attestation. The current working placeholder is the synthetic
fixture runner; the real adapter is not yet implemented.

```sh
python3 tools/native-vulkan/run.py title --config /private/config.json \
  --out /private/new-receipt-directory --timeout 120
```

Never upload title captures, title binaries, private configuration, shader
dumps or private logs to public CI.

## Recorded validation

See [NATIVE-VULKAN-RECEIPTS.md](NATIVE-VULKAN-RECEIPTS.md) for the immutable initial software-GPU result. The subsequent locked-build and PE/Wine jobs are separate evidence, not assumed passed.

## Next implementation work within the approved roadmap

Finish V00 source acquisition and V01 hardware qualification while extending
the smallest missing V02/V03/V04/V05 features that unblock the actual V06
provider adapter. Reuse accepted receipts; don't repeatedly qualify unrelated
components. V07/V08 code may be developed in parallel but no title launch or
gameplay performance claim is authorized by synthetic evidence. Do not deviate
from the approved roadmap without the maintainer's approval.
