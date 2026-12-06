# Native sparse image tile backing

Hardware report for RTX 4050 (10de:28e1), baseline 4ede715:
sparseBinding, sparseResidencyImage2D/3D, sparseResidencyBuffer, alias and
strict nonresident support were advertised; all six memory controls passed.
The seven tested color formats reported sparse granularity (RGBA8/BGRA8
128x128, R8 256x256, RGBA16F 128x64, BC1 512x256, BC3/BC7 256x256).

The new opt-in WORMHOLE_NATIVE_SPARSE_IMAGES=1 requests 2D sparse
residency on a suitable graphics/compute/sparse queue. The native Store
reserves optimal images without backing, queries the actual memory and
sparse requirements, validates tiles against mip/layer extents, binds and
unbinds independent VkDeviceMemory allocations via the existing timeline,
and includes the allocations in the common pressure/slot/accounting
limits. Explicit synchronous upload/readback of resident ordinary color
tiles preserves bytes, including block-compressed payloads. A newly bound
tile is undefined until uploaded. Unbound/uninitialized readback fails.
Unbinding intentionally discards contents; a caller must save and restore
them before discarding if needed. No automatic eviction is enabled.
Metadata-bearing images and opaque mip tails are not backed by this path.
The private Store API is not yet exposed to retail RPC or descriptors.
No guest alias semantics or 3D sparse binding is claimed.

The hosted unit test checks geometry/edge and tail rejection. The ignored
physical test covers seven formats, budget rollback, bind/unbind/remap,
readback, preservation of a neighboring tile and independent accounting.
Run with the exact RTX 4050 selection and validation enabled. Physical
execution, opaque tail mapping, descriptor coverage and title admission
remain pending. The consolidated MVP rejects the new flag until those
contracts are implemented.
