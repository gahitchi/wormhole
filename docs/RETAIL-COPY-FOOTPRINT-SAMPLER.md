# Retail copy footprint and standard sampler compatibility

Slot 38 uses the reviewed ordinary D3D12 GetCopyableFootprints signature
(TuxBox 6e2c5dab406139014ed3f710151de023519c4265, device/allocation.rs).
The independent native metadata planner supports bounded single-plane buffers,
1D/2D array resources, 3D mip volumes and BC blocks, with 256-byte pitch,
512-byte relative placement and tight final-row size. It checks all requested
subresources and arithmetic before publishing outputs. Invalid requests
return all-ones sentinels for bounded arrays; no resource is allocated.
Packed depth/stencil, video/planar and multisampled footprints remain rejected.
A successful footprint query is not physical allocation or copy admission.

Slot 22 uses the ordinary D3D12_SAMPLER_DESC signature reviewed in the same
reference revision (device/views/creation.rs). The standard filter is
normalized into the existing 21-word extended sampler record and stored in
the actual retail descriptor heap, not the legacy descriptor object array.
Point/linear combinations, supported anisotropic ratios and supported
comparison/min/max reductions are admitted through the existing record
validation. Reserved encodings and comparison NEVER are rejected; native
sampler precision and actual descriptor consumption require physical tests.

References: Microsoft GetCopyableFootprints documentation and the public
D3DX12GetCopyableFootprints helper describe the metadata contract, not the
Xbox GPU resource layout. No reference implementation source is imported.
The portable test exercises dimensions, mip/array ordering, compressed blocks,
overflow, invalid ranges, and the complete 512-case filter encoding matrix.

## Device feature queries (slot 13)

Reviewed Scarlett feature record sizes are handled without overwriting caller
extensions. Standard format support and MSAA quality query the actual native
Vulkan image-admission contract through opcode 126. Unsupported dense formats
return zero support; no UAV/atomic/conformance tiers are inferred from the
physical adapter alone. Plane-count, root signature 1.0, Options5 and Options7
are local bounded record operations. Global Options and GPU VA capability
records remain explicitly unsupported rather than claim incomplete tier or
address-width semantics. Packed depth/stencil plane count does not imply copy
support. A portable ABI test and software Vulkan RPC test are in CI.
