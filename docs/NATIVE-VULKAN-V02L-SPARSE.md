# V02L — native sparse buffer mapping, initial host profile

Opt in using WORMHOLE_NATIVE_SPARSE_BUFFERS=1. Device selection requires
sparseBinding and sparseResidencyBuffer and the selected graphics/compute
queue must advertise SPARSE_BINDING. No silent fallback. The host enables
these features only for this opt-in session. New RPC 45 reserves a
transfer-only VkBuffer, 46 binds/unbinds one 64 KiB page, 47 destroys.
Driver alignment must divide 64 KiB. Up to eight 4 MiB reserved buffers,
64 resident pages total; logical address extent and actual allocations
are counted separately. No BDA exposure, no aliased sparse bindings,
no uninitialized reads in the fixture. Copies crossing holes are rejected
before command recording. Timeline dependency orders binds with all
other queue submissions; unbound memory is released only after completion.
The test exercises separated resident ranges, cross-hole rejection,
duplicate/misaligned binds, unbind and rebind, byte-exact copies and stale
handle rejection. Actual device qualification pending. This is not a
full Xbox reserved-resource or MakeResident/Evict implementation.

References: Vulkan sparse memory chapter, VkSparseMemoryBind and
vkQueueBindSparse. Pinned TuxBox device.rs and device/reserved.rs confirm
slots 30 (reserved), 34/35 (resident/evict), 42 (tiling); distinct
operations. No guest slot exposed by this commit. No title execution.
