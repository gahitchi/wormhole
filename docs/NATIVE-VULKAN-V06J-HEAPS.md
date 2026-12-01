# V06J — Persistent Xbox memory heap path

Reviewed Xbox ABI slots 28 (CreateHeap), 29 (CreatePlacedResource) and heap
slot 8 (GetDesc) against TuxBox 6e2c5dab406139014ed3f710151de023519c4265,
runtime/d3d12/src/device/heap.rs and device.rs.

The restricted DEFAULT / ALLOW_ONLY_BUFFERS heap owns a single persistent
device-local Vulkan buffer allocation. Nonoverlapping row-major COMMON
buffer resources are bounded views at 64 KiB-aligned offsets, with rounded
reservation spans. Heap IDs cannot be used directly for read, write,
fill, copy or resource destruction. Heap release disallows new views
but preserves backing until all views are released. Recorded command
lists retain resources, and copy lowering resolves physical offsets
before checking overlap and transfer hazards. The local backing is never
CPU mapped. COPY queue COMMON buffer promotion/decay is the only supported
placed-resource command profile.

PE fixture exercises two placed views, overlap/misalignment/out-of-bounds
rejection, Map rejection, external heap and placed-handle release before
submission, upload-to-placed-to-placed-to-readback chain and exact changed
bytes. One GPU allocation for the heap, no per-view allocation.
Qualification pending. This is not XMem page import, general aliasing,
guest VA, texture placement, UAV or residency support. Existing reference
backend unchanged. No title inputs.
