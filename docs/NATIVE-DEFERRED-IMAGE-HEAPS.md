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

## Per-resource physical commitment (separate opt-in)

WORMHOLE_NATIVE_SPLIT_IMAGE_HEAPS=1 creates non-aliasing logical image heaps
with independent per-image Vulkan allocations. The first placement does not
materialize the full heap. Its physical offset is zero while its logical
placement offset and reserved extent remain in the heap range index.
Each successful placement charges VkMemoryRequirements::size; destruction
releases that allocation independently, including retirement after a
pending submission. A closed heap is retained until its last range retires.
Accounting independently verifies range ownership and counts each physical
allocation once. Both previous heap modes remain unchanged by default.

This mode is valid only for the existing nonoverlapping, non-aliasing
image heap contract, where fresh images have undefined contents. It does
not implement sparse mip mapping, memory alias coherence, or automatic
live image eviction. Per-image allocations can increase driver allocation
counts and fragmentation; existing record/allocation bounds remain active.
No title admission without qualification and comparable memory measurements.

The Vulkan regression reserves eight placement extents with a physical cap
of two, places at disjoint logical offsets, rejects overlap and failed
admission without publishing state, verifies bytes in two live images,
reclaims an independently backed image after async transfer retirement,
reuses the logical offset and verifies final accounting. CI pending.

## Shared-heap asynchronous retirement

Placed images in every heap mode now revoke their guest-visible identity at
destruction without blocking on pending GPU work. Their native handles,
heap ranges and physical backing stay retained until the last recorded
hazard retires. A disjoint placement proceeds without waiting. An overlapping
live range is rejected before any wait; overlapping retired ranges wait
through the greatest relevant ticket, then revalidate the range index.
Closing the heap retains it while retired images still own ranges.
The regression uses actual async image readback, unrelated placement,
retired-range reuse, and heap close while a transfer is pending. This does
not implement eviction of images still logically alive. Qualification pending.
