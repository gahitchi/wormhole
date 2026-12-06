# Native deferred image heap backing

This is the native counterpart of the deferred-first-backing principle
investigated in TuxBox. It is not a port of its D3D12 tile-mapping code.
WORMHOLE_NATIVE_DEFER_IMAGE_HEAPS=1 enables logical image heap reservation
without immediate VkDeviceMemory allocation. Default remains eager. The
first valid placed-image creation allocates the full heap, checks physical
and RAM budgets, binds the image, creates its view and only then publishes
the backing. Failed placement leaves the heap unbacked and uncharged.
An unused heap can close without ever allocating Vulkan memory. Once backed,
it retains memory while any placed resource is alive. Empty open heaps
retain backing unless pressure requires reclamation (see follow-up below). Committed images remain eager.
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

## Pressure reclamation follow-up

With the same deferred-heap opt-in, allocation pressure can release an open
heap's physical backing only after all placed images have been destroyed and
the independent hazard tracker confirms no pending access. The logical heap
and capacity remain stable; the next valid placement rematerializes it.
Prefer the requested heap, then the largest eligible backing. Host RAM
pressure considers only host-backed heaps. No other allocation policy is
changed. The contract excludes physical alias preservation, so the newly
created image starts undefined, as before. No live image contents are
removed. Tile pools are excluded because unmapped tiles can retain data.

The new Vulkan test forces two reclaim/rematerialization cycles under a
static physical cap, rejects allocation when all heaps are live, and checks
byte-exact transfer results for both a retained image and a newly initialized
image. Test and title performance evidence pending.
