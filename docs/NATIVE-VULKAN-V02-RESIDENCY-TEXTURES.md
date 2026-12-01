# V02 combined residency and texture placement candidate

This candidate introduces two real allocation contracts. Device slots
34/35 implement a reference-counted residency subset for committed
host-coherent transfer buffers, with no BDA exposure. Opt in using
WORMHOLE_NATIVE_RESIDENCY=1 on both sides. New RPC 52 preflights the
entire list, rejects duplicates, invalid objects and underflow, stages
CPU snapshots before freeing any buffer, and stages restored allocations
before publishing them. Restore failure frees staged allocations and
preserves the prior evicted state. CPU snapshots are capped at 16 MiB;
logical handle and accounting survive eviction. Copy/map reject nonresident
objects. Zero-count calls succeed. Application synchronization remains
required. This is not general residency: device-local heaps, descriptors,
query heaps, images, XMem and BDA-visible resources are deliberately
excluded. CPU snapshots consume RAM, so this is not a reduction in total
system memory or an OS-managed pagefile implementation.

Texture heaps use genuine separate optimal-image-only VkDeviceMemory
allocations. RPC 53 queries driver requirements, 54/55 creates/closes
an image heap, 56 binds a placed image at a validated offset. Check size,
alignment, memory type bits, dedicated requirement and interval overlap.
Closing a heap retains existing images until last destruction; count
physical backing once, retain committed image path. Guest
WORMHOLE_NATIVE_TEXTURE_HEAPS=1 enables allocation info and the two
texture-only heap classes for the existing color 2D single-mip/layer
formats. No depth, BC, arrays, sparse images, aliasing or mixed buffer/
image heaps in this patch. Chosen heap type is checked at placement.
The query includes driver alignment; no assumed console swizzle layout.

Reference: Microsoft ID3D12Device MakeResident/Evict documentation
(reference count, physical owner, contents, synchronization).
Vulkan VkMemoryRequirements, vkBindImageMemory and
VkMemoryDedicatedRequirements. Tests and combined physical acceptance
pending; do not close V02 on implementation alone.

Combined PE fixture exercises reference counts, invalid and duplicate
objects, mapped/evicted rejection, paired restoration and a byte-exact
512-byte transfer; two placed color images share one heap and survive
heap close; overlap/alignment/bounds rejection and pitched copy/padding
checks follow. Host fixture checks invalid batch preflight without
partial restoration, two restored patterns and destruction while
nonresident. Actual allocation-failure rollback is still unqualified:
logical quota also counts evicted buffers, so a deterministic restore
OOM cannot be assumed from a static cap alone. No artificial physical
exhaustion. The focused fixtures are pending execution.

Independent WORMHOLE_NATIVE_PHYSICAL_BUDGET_MIB=1..runtime physical cap
(default unchanged) enables real bounded rollback qualification. The
host test now uses 64 MiB logical/16 MiB physical, two 4 MiB evicted
objects and an 11 MiB live pressure allocation. One staged restoration
must succeed and the next reject; require rollback marker staged=1,
prove both objects remain evicted, remove pressure and restore data.
The texture fixture uses a changed pixel pattern to distinguish image
execution from stale readback, retaining padding. Both tests are added
to the full Foundation gate; fast CI compiles the new guest. No real
VRAM exhaustion or laptop run yet.
