# V02D corrected and V02E hardware receipts

User-supplied output at dcdde29bcb19cb508ec10f62ee3db24f5c68b25b.
NVIDIA 10de:28e1; full corrected workflow 46620490727 succeeded.

- Recycle: pending timeline 1, retire at 2, completed at 3; old generation
  1, new generation 3, reused offset 0. 512 checked bytes, one allocation,
  premature reuse and stale identity rejected; zero validation errors.
- Staging: memory type 1, heap 0, non-host-visible, never mapped, 384 bytes.
  Type 2 heap 1 staging 608 bytes. Three pooled backings, one address dispatch.
  32 uploaded bytes, 448 readback bytes, 992 explicit allocated bytes,
  four commands, two pipelines, 3285456 ns; zero validation errors.
- Incorrect shader rejected. V02 STAGING PASS mode=device upload=32
  readback=448 direct_mapping=0 mutation_rejected=1.

These close the narrow V02A–E fixture gates. No title performance claim.

## V02F source-grounded heap subset

Reference inspected through public TuxBox commit
6e2c5dab406139014ed3f710151de023519c4265, runtime/d3d12/src/device.rs,
device/heap.rs, device/allocation.rs, device/heap/virtual_place.rs,
device/heap/backing.rs and runtime/xmem/src/lib.rs. Slots 28 and 29 create
heap and placed resource; 44 and 133 use guest-address placement; 74/75
register/unregister pages. Reference validates ownership, resource
description, and allocation fit, then wraps a host COM resource.
XMem backing exports supply contiguous or scattered holds and invalidation
callbacks. These must be preserved through a real provider bridge; they
are not implemented by a VkBuffer alias alone.

Independent GPL implementation accepts copied x64 public-compatible
D3D12_HEAP_DESC (48 bytes) and D3D12_RESOURCE_DESC (56 bytes) for a strict
DEFAULT heap / row-major buffer subset, one node, common initial state,
64 KiB logical placement alignment, non-overlapping live ranges. It
rejects other heap profiles, textures, unsupported flags/state and foreign
owner IDs, validates actual command bounds, checks UAV permission and
retains a heap backing for live placed resources after releasing its handle.
The bridge lowers reviewed descriptors to existing native Vulkan IR, not
host D3D12 calls. It uses a single native buffer for the logical heap, not
an Xbox native layout or individual VkBuffer object per placed resource.
The 64 KiB placement rule is a conservative subset, not a complete
resource-allocation-info implementation. This models retained backing,
not an assertion that the title may destroy arbitrary live COM heaps.

The Windows fixture includes the real public D3D12 header and static
layout assertions, emits the copied descriptors, and CI compares its
output under Wine to an independent Python packet. The host test executes
that same packet through native Vulkan in staged mode. No COM vtable or
in-process PE-to-host transport is implemented yet. Do not expose this
packet parser as a replacement d3d12_xs.dll. XMem guest-page import, actual
device/resource identity, heap types, state translation, alias barriers,
residency and XG texture layouts require further source-driven integration.

V00 still needs pinned Leonida source and exact private provider source
identity; reuse public source and private receipts without publishing
title material. V02F exit is not satisfied by the bounded subset.
