# V03C translated image and immutable bindless snapshot

Source reviewed in supplied pinned Leonida archive:
tools/rdna2spirv.py desc_lookup, desc_probe, image_load_typed and metadata;
runtime/src/descriptor_table.h, vulkan_bindless.h and gfx10_descriptors.h.
Independent Rust implementation of ABI: mask then 10 dwords per slot
(8 key, index, marker), FNV over dwords, max eight probes, index 0 fallback.
The actual shader does not check the occupancy marker; zero key is reserved
and empty slots have zero index. Immutable snapshots reject duplicate keys,
out-of-range indices and unplaceable collision sets, growing within a cap.
No updates to a descriptor set or table in flight. S# padding helper follows
the ABI, but actual sampler lookup is not yet exercised.

A synthetic independently authored wave32 image_load listing is compiled
by the pinned external translator. It reads T# from s4..s11 and writes the
fetched red component bits to a guest address from s0:s1. Three dispatches
select two R32_SFLOAT images using colliding keys and a missing key that
selects fallback index 0. A 1024-byte GPU arena checks all output/guard
words (1.0, 2.0 and 0.25). The descriptor table is in staged device-local
memory, binding 0 contains three fully populated sampled images, binding 1
one sampler, binding 2 the table. Runtime array and dynamic sampled indexing
features are explicitly negotiated; no update-after-bind feature is assumed.
The T# keys are synthetic identities with a real format field; not decoded
title texture descriptors. Only the float fetch path is qualified by this
fixture. Full ABI, wave32, one compute queue, immutable descriptors.
No general root signatures, typed integer/sampler coverage, XG tiling,
multi-queue lifetime, or title-facing integration claimed.

Hosted CI compiles and validates the image module and runs Rust unit tests.
GPU execution requires the NVIDIA hardware; the software profile of V03B
does not qualify the image path. Keep V03B's four accepted hardware receipts.
