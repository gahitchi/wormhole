# V02A hardware receipt and V02B placement

User-supplied output, revision af4472eec6d457fd645d5fdfdcd6cbbbdd3ed20b.
RTX 4050 (10de:28e1), driver 620.73.04, Vulkan 1.4.357.

V02_POOL buffers=4 blocks=1 buffer_allocation_bytes=896 dedicated_blocks=0
FOUNDATION PASS scope=synthetic readback_bytes=856 commands=4 logical_bytes=856 physical_allocation_bytes=896 pipeline_builds=0 elapsed_ns=2789669 validation_errors=0
V02 POOL PASS buffers=4 allocations=1 dedicated=0 bytes=896

Previous model allocated once per buffer. Allocation count reduced from
four to one for this fixture; not a title memory-saving claim. Accept V02A
without rerunning unchanged tests.

Capabilities: buffer device address, descriptor indexing, runtime descriptor
array, subgroup size control available. Subgroup min/default/max all 32;
wave64 cannot be requested natively on this adapter. Heap 0 device-local
6439305216 bytes; heap 1 non-local 12274553856 bytes. Type 2 host-visible
coherent non-local; type 3 also cached; type 4 host-visible coherent local.
These are reported properties, not free memory or feature enablement.

V02B: explicit default/host/local coherent buffer placement; host/local
are strict, no implicit fallback. Per-heap allocation caps use
VK_EXT_memory_budget free-space snapshot if advertised, otherwise heap
size. The fixture's separate 128 MiB cap still applies. The snapshot is
not a reservation or live residency measurement. Images retain separate
device-local allocation. WORMHOLE_HEAP_CAP_BYTES may lower the per-heap
limit for deterministic rejection tests.

Hardware test: tools/native-vulkan/test_placement_gpu.py reuses the already
qualified V02A fixture under both explicit modes and verifies actual selected
heap accounting and forced budget rejection. A device without both
compatible types must not claim this dual-mode test passed.

Future V02 work: actual GPU addresses, dynamic allocator lifetime/reuse,
noncoherent and device-only staging paths, Xbox heap ABI. No roadmap change.
