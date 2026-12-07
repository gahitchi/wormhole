# V07 guest reserved textures

This candidate connects the guest's reserved 2D resource interfaces to native Vulkan sparse images. Enable the guest/provider with WORMHOLE_NATIVE_XBOX_SPARSE_TEXTURES=1 and the host with WORMHOLE_NATIVE_SPARSE_IMAGES=1 plus WORMHOLE_NATIVE_XBOX_SPARSE_TEXTURES=1. The existing texture heap gate remains independent. The D3D12 backend is unchanged.

## Supported contract

- Single-sample 2D textures and arrays, explicit mip count, 64 KiB undefined swizzle, no resource flags.
- RGBA8, BGRA8, R8, RGBA16F, BC1, BC3 and BC7 UNORM; require matching physical sparse geometry and format capabilities.
- GetResourceTiling reports checked standard tile dimensions and packed mip groups. A packed tail is mapped as a complete contiguous region, never as independent opaque fragments.
- Non-RT/DS texture heaps choose an exclusive placed or sparse backing class. Guest mapping references retain heap lifetime. Native bind validation precedes guest mapping publication.
- UpdateTileMappings supports linear and box regions with map, NULL and SKIP ranges. Full-subresource buffer/texture copies preserve row pitch and padding, execute in queue order, and require complete residency.
- Native sampled views retain exact mip and array ranges. Normalized graphics tables admit single-layer 2D sampled views; native registered view paths can retain arrays. Sampling requires defined resident tiles.
- Production RPC 129, version 1: create, geometry, destroy, explicit heap create/destroy, region mapping and pitched transfers. Test-only controls remain separate.

## Deliberate restrictions

4096 tiles per resource; reject shared multi-layer opaque tails, incompatible tile shape, partial/noncontiguous packed-tail bindings, physical alias/reuse-single mappings, standard swizzle, sparse RT/DS/UAV and undefined/nonresident sampling. Whole-resource transitions and full-subresource linear transfers only; CopyTiles, partial rectangular transfers, texture-to-texture sparse copies, and general sparse compute-list transfers are not yet implemented. Unsupported cases are not approximated.

Tile shape and packed mip contracts: Microsoft D3D12 GetResourceTiling / D3D12_PACKED_MIP_INFO and D3D11 texture2D subresource tiling documentation. BC native descriptor encodings follow Mesa GFX10 resource format enumeration; dense texel-format registry remains unchanged.

## Qualification

Standard CI builds the host and guest provider, executes the portable layout regression, and checks that production sparse RPC is disabled when not enabled. Physical qualification uses the sparse hardware runner and exercises RGBA8/BC1 pitched round trips, mip tails, residency rejection, mapping cleanup and production RPC. Physical tests need a sparse-residency-capable GPU; CI compilation and software Vulkan results do not prove this. Full guest COM execution and title gameplay require further validation.

## Rectangular transfer extension

The region candidate adds production command 11 (52-byte payload): image, buffer, first copied byte offset, row pitch, subresource, direction, and four unsigned rectangle coordinates (x, y, width, height). It splits transfers over intersected native sparse tiles, clips edge tiles, and keeps untouched buffer padding and initialized texels unchanged. Block-compressed copies require block alignment except at valid image edges. The entire transfer is preflighted; partial writes to undefined tiles are rejected until whole-tile initialization is established. Guest copy boxes support independent image and linear-buffer positions. Direct, copy and compute command lists can issue supported transfers; compute lists restrict states to COMMON, COPY_SOURCE, COPY_DEST and NON_PIXEL_SHADER_RESOURCE. The earlier full-subresource wire remains supported. Physical qualification includes a cross-four-tile update and readback with untouched data comparison for RGBA8 and BC1. CopyTiles and sparse-to-sparse image copies remain unsupported.

## Native image-to-image copies

Production command 12 accepts distinct sparse image IDs, source and destination subresource indices, source x/y/width/height and destination x/y. Both subresource indices UINT32_MAX and zero coordinates select an entire resource with identical dimensions, format, mip count and array size. The host preflights every affected physical range, initialized source tile and destination tile (partial writes require prior initialization), rejects overlapping physical source/destination mappings and records vkCmdCopyImage directly with appropriate GENERAL-layout and transfer dependencies. No temporary buffer or CPU readback participates in the copy itself. The guest routes CopyTextureRegion and CopyResource to this path on direct/copy/compute lists, preserving command order. Full resource copies are preflighted as a unit (bounded to 8192 source+destination tile/mip references), but an error in a later distinct queue operation is not a rollback of earlier submissions. Same-resource copies and dense/sparse mixed copies remain unsupported. CopyTiles is not approximated with Vulkan's implementation-defined sparse tile byte layout. Tests exercise full mip chains, cross-tile offsets, untouched texels, invalid late mips, physical residency holes and cleanup. Hardware validation is required.

## Mixed dense/sparse image copies

Command 12 now also admits exactly one ordinary native 2D dense endpoint, including qualified committed and placed mip planes. Dense resources retain their existing exact rectangular coverage and layout provenance; sparse resources retain per-tile and packed-tail initialization. Both directions use vkCmdCopyImage with native transfer dependencies. Source and destination formats must match, every copied source region must be defined, all affected sparse tiles must be resident, and partially written sparse destination tiles must already be initialized. Dense partial writes publish only the copied rectangle. Full-resource copy preflights every subresource before issuing commands. Physical source/destination allocation intervals are checked. Mixed transfers exclude CPU-addressed, linear/typed backing, multisample, depth, microtile and packed storage profiles. The guest uses the same ordered image-copy transport, with no D3D12 backend changes. Tests cover both directions, partial dense provenance, full mip chains and cleanup. Mixed BC image transfers still need dense compressed image support; current mixed-format coverage is RGBA8 and R8. Same-resource copies and CopyTiles remain unsupported. Physical qualification remains necessary.
