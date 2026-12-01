# V02B hardware receipt and V02C device addresses

User-supplied qualification stdout at revision
86cf7a044c1bd6ead8e9279a11135dbe0dc6c7ae. NVIDIA 10de:28e1.

- Strict host: memory type 2, heap 1, 896 bytes, one block, 725483 ns.
- Strict local: memory type 4, heap 0, 896 bytes, one block, 676365 ns.
- Both: four buffers, 856 readback bytes, zero validation errors.
- VK_EXT_memory_budget snapshot available, forced cap rejection passed.
- V02 PLACEMENT PASS strict_host=1 strict_local=1 budget_rejected=1.

Single small-workload timings are not performance comparisons or VRAM
residency evidence. Preserve the accepted receipt without repeating V02B.

## V02C

New synthetic opcode 14 (address add): a source handle, b source byte offset,
c destination handle, d destination byte offset, e size in bytes, f wrapping
u32 addition constant, g reserved zero. Bounds, alignment, residency and
overlapping source/destination spans are checked before GPU work. Buffer
device address is enabled only for packets that use this opcode. Buffer
usage and memory allocation flags are added together; actual Vulkan device
addresses are acquired after binding, not calculated from host memory
pointers or guest virtual addresses. The offset is relative to the bound
buffer, not its containing memory block.

The shader uses physical-storage-buffer references through two push constants.
No descriptor set is involved in this fixture. It is not a translated RDNA2
shader, Xbox VA ABI, general arbitrary pointer access or production address
table. GPU addresses are execution-lifetime values, never serialized into
guest packets or receipts. Aliased spans share the backing's device address.
The test includes wraparound, guard bytes, distinct backing, nonzero offsets,
overlap rejection and a valid but wrong shader mutation.

V02 next: allocator lifetime/reuse, device-only staging and real heap ABI.
V00 source review remains open; V03 must honor 32-lane physical subgroup
limits on RTX 4050.
