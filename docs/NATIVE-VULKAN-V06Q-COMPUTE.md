# V06Q — Native translated compute root UAV

The opt-in compute profile requests actual shaderInt64 and Vulkan buffer
device address features. Persistent DEFAULT buffers can opt into UAV use,
and a nonreused bounded guest VA namespace maps to resource IDs and
validated byte offsets. No native device pointer is exposed. Root signature
slot 16 accepts one explicit all-visible UAV root descriptor at u0/space0;
slot 62 creates a persistent native translated compute pipeline using
exact registered full guest shader/container and root identity.

Xbox compute list slots 25, 33, 45, 14 record PSO, root, root UAV and
dispatch. One 64-lane emulated-wave64 group per list, no arbitrary compute
state. Host resolves the buffer range to a real native BDA and writes the
translator's split ABI tail into a persistent Vulkan UBO descriptor (set
1 binding 0). Vulkan dispatch writes the selected 256-byte range; separate
copy queue reads it back. COMMON buffer promotion/decay, synchronous
execution and external synchronization are required. The independent PE
fixture checks two offsets, out-of-bounds VA rejection, one reused PSO
and 128 exact output words from pinned binary-origin compiler receipts.

This is actual root UAV binding, not general shader-visible descriptor
heaps, root tables or title shader compilation. Exact profile only;
no support for arbitrary dispatch sizes, writable XMem, UAV barriers
or general compute scheduling. Hosted qualification pending.
