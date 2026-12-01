# V02C hardware receipt and V02D lifetime recycling

User-supplied output at 86624a68e8a677931d29ea411345b3d83ab315b2.
RTX 4050 (10de:28e1), driver 620.73.04, Vulkan 1.4.357.
Full software CI run 46619139635 completed successfully.

- SPIR-V PhysicalStorageBufferAddresses capability confirmed.
- Two buffers, one 256-byte allocation, 256 logical/readback bytes.
- Two address-based dispatches, four commands, one pipeline, 9540382 ns.
- Zero validation errors. Alias offset, overlapping access rejection and
  incorrect shader mutation all passed.
- V02 ADDRESS PASS physical_load_store=2 alias_offset=1 overlap_rejected=1 mutation_rejected=1.

Accepted narrow synthetic receipt; no claim about title memory or FPS.

## V02D

The single-queue arena adds aligned first-fit allocation, never-reused
generation IDs, deferred retirement, monotonic completion and coalescing.
The callback must destroy retired Vulkan resources before returning ranges.
The standalone --recycle GPU fixture binds two live buffers to a single
coherent allocation, submits work behind an unsignaled timeline semaphore,
rejects early reuse, releases the gate, observes actual completion, destroys
the retired buffer and binds a new buffer at the same offset. A second
submission verifies the new contents and the untouched neighbor. PASS is
printed only after Vulkan validation and cleanup.

This is a physical proof of lifetime-safe recycling, not yet a persistent
allocator integrated into the batch renderer. The arena currently uses
caller-provided last-use values and one trusted queue completion timeline;
multi-queue lifetime tracking, resource reference counting, dynamic heap
growth, noncoherent mapping and title ABI integration remain open.
