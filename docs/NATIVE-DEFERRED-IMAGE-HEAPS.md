# Native deferred image heap backing

This is the native counterpart of the deferred-first-backing principle
investigated in TuxBox. It is not a port of its D3D12 tile-mapping code.
WORMHOLE_NATIVE_DEFER_IMAGE_HEAPS=1 enables logical image heap reservation
without immediate VkDeviceMemory allocation. Default remains eager. The
first valid placed-image creation allocates the full heap, checks physical
and RAM budgets, binds the image, creates its view and only then publishes
the backing. Failed placement leaves the heap unbacked and uncharged.
An unused heap can close without ever allocating Vulkan memory. Once backed,
it retains memory until closed and the last placed resource retires; no
data is discarded on temporary emptiness. Committed images remain eager.
Image and image-heap admission also reclaims pending retirement when logical
or record pressure blocks creation, matching the existing buffer behavior.

This does not implement per-tile sparse image mapping, automatic live-image
eviction, alias coherence or partial heap commitment. A logical reservation
can later fail first placement if the entire backing does not fit. Do not
enable for production title runs without backend qualification. No current
claim of savings in real gameplay.

The Vulkan regression verifies unused reservation and destruction, invalid
offset rejection, physical budget refusal and rollback, first placement,
retention across reuse and close, final cleanup, and independent accounting.
Existing eager path controls remain unchanged.
