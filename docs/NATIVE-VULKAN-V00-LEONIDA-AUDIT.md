# V00 Leonida source review and V03 compiler acquisition

Archive provided by maintainer: leonida-public-review.tar.gz. 205 entries
checked for exact byte length, SHA-256 and Git blob SHA-1 against manifest.
Archive states upstream commit 05b8a67a96c16eb026177cc0d9278a9fba4d7a39,
tree 0f038ae6c6fdb4fd2ef765367a7bd4593e05b997, 2026-11-23. This verifies
internal archive consistency, not a signed upstream commit or a complete tree.
Corrected Wormhole V02F workflow 46621827699 passed Lavapipe and Wine.
V02A–E and V02F narrow default-buffer subset receipts remain accepted.

## Reviewed interfaces

- tools/rdna2spirv.py: direct SPIR-V, per-invocation register state, structured
  control flow and dispatch-loop fallback; wave64 CS/MS workgroup exchange,
  partition-invariance analysis for VS/PS/GS; strict tier-C rejection option.
  Metadata records features, capabilities, stage, subgroup, local size,
  shared bytes, descriptors, push constants, source hash and other ABI data.
- runtime/src/vulkan_replay.h: ShaderUserData has 32 u32 SGPRs, u64 heap
  base, u64 code base, size 144. Compiler optionally uses 128 bytes push
  constants and set 1 binding 0 uniform tail (16 bytes for ordinary shaders,
  24 for mesh compute). Do not assume 144 bytes on all devices.
- docs/d3d12_vulkan.md sections 3.3–3.5: one BDA arena, address arithmetic
  heap_base + console_va, low-4-GiB shader-visible descriptor addresses,
  separate image keys. V# fields are 48-bit: arbitrary per-buffer negative
  bias is not a generally valid solution. Root SGPR packing varies by stage
  and signature; no universal slot layout inferred from the default packer.
- runtime/src/descriptor_table.h, gfx10_descriptors.h, vulkan_bindless.h
  and translator desc_lookup: T#/S# values, set 0 descriptor arrays and
  binding 2 hash table, 8-word keys, index and pad; bounded probes and
  explicit fallback. The full contract must be shared, not guessed.
- runtime/src/vulkan_backend.h and vulkan_replay.h: context/queue/fence
  execution and layout tracking separated from COM; cross-queue retire
  tickets, deferred deletion and submission holds. Missing local headers
  include buffer_va_index.h, queue_holds.h, retire_tickets.h, queue_families.h,
  resource_tiling.h and xdxr_build.h.
- runtime/shims/d3d12_vulkan_device.cpp: Windows frontend creates a Vulkan
  device using vulkan-1.dll and Win32 surface handling. Its PC-shaped
  object model is wrapped by the Xbox ABI proxy. runtime/CMakeLists.txt
  builds it under the Windows runtime path using generated COM stubs and
  Windows SDK headers. This is not a drop-in Linux-native Rust module.
- runtime/src/vulkan_memory.h: prefers compatible memory types, distinguishes
  host-visible device-local memory from small BAR windows, reports spills.
  Existing Wormhole memory gates need not be discarded.
- docs/d3d12_vulkan.md lists open ABI/feature questions and upstream test
  measurements. These are upstream claims, not locally reproduced title
  execution. Source review confirms implementation structure, not coverage.

## Decision within approved roadmap

Reuse the pinned translator via a narrow external compiler boundary before
considering source import. Preserve Wormhole Rust/Ash native executor and
TuxBox reference; no switch to a Windows-only runtime or host D3D12.
V03 and V02F overlap: the shader contract determines the next memory
address/descriptor representation. Avoid arbitrary per-buffer pointer
biasing for guest descriptors; plan a checked arena or other proven
compatible address mapping before real translated shader execution.
Do not declare V02F complete or replace the existing provider.

The uploaded subset misses all nine direct local imports in rdna2spirv.py:
report_paths, shader_ir, replace_retry, cfg_structure, fssm_header,
lane_masks, shader_meta, wave64_emulate_opt, wave64_halves. It also lacks
additional local dependencies and build helpers. The pinned checkout on the
maintainer laptop can supply these directly. Root GPLv3 license verified;
rdna2_isa_tables.py identifies AMD MIT-derived tables. No upstream source
is copied into Wormhole in this commit. Full dependency/license review
remains necessary before distribution or vendoring.

## First V03 compiler boundary

tools/native-vulkan/qualify_leonida_compiler.py exports the pinned tracked
tools directory and LICENSE from a local Git object database, checking
the commit tree and translator blob reviewed above. It translates two
independently authored synthetic compute listings using public FSPX-style
dispatch metadata, strict wave options and real SPIR-V validation, then
checks metadata and records identities. No title inputs or GPU execution.
The listings exercise lane numbering and a physical store in wave32 and
wave64; the wave64 listing reads lane 40, so it needs cross-half semantics.
A subsequent native Vulkan dispatch must compare all output words on the
RTX 4050 before claiming semantics are qualified. The 144-byte and
128-byte-plus-tail variants are emitted separately. The wrapper does not
claim a general shader ingestion pipeline or translate proprietary inputs.

The standalone compiler workflow fetches the exact upstream pin; remote
access from hosted CI is not yet demonstrated. A local checkout is the
offline acquisition route. V00 remains open for dependency closure,
provenance and the actual PE-to-host boundary. No roadmap change.
