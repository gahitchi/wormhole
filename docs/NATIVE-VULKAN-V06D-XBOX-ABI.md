# V06D — Reviewed Xbox base ABI transfer path

Independent experimental PE DLL, not a replacement for the complete
production provider. Built as d3d12_xs_native.dll; never installed over
the reference d3d12_xs.dll. No PC D3D12 or DXGI import.

Reviewed ABI facts (TuxBox revision 6e2c5dab406139014ed3f710151de023519c4265,
Apache-2.0 upstream; no source code copied):
- runtime/d3d12/src/lib.rs: factory signature, versioned parameter records.
- runtime/d3d12/src/device.rs: device slot 8 queue, 9 allocator, 27 committed
  resource, 36 fence, 73 Xbox list; resource slots 8 Map, 9 Unmap,
  10 hidden-out description, 14 heap properties; allocator slot 8 Reset.
- runtime/d3d12/src/device/queues.rs: 16-byte Xbox list descriptor.
- runtime/d3d12/src/device/resources.rs: map/unmap and description ABI.
- runtime/d3d12/src/commands.rs and commands/compute.rs, commands/submit.rs:
  base list 8 type, 9 Close, 10 Reset, 15 CopyBufferRegion; queue 10 Execute,
  14 Signal, 15 Wait. Do not substitute desktop vtable slot numbers.
- runtime/d3d12/src/device/fence.rs: 8 completed, 9 event, 10 signal.
- runtime/d3d12/src/proxy.rs: IUnknown and child GetDevice slot layout.
- Standard GUIDs and public structs are supplied by MinGW headers.

Implemented: base device factory for exact default 0x20002/0x20004
records, COM identity/refcounts, child parent ownership, upload/readback
committed buffers, bounded single Map/Unmap, copy queues, allocators,
recorded copy lists, synchronous fences and immediate satisfied events.
Unsupported signatures fail fast; known unsupported options reject
explicitly. No fabricated GPU addresses, unsatisfied waits, feature
advertising or fallback. Calls require external synchronization beyond
atomic reference counts; one host/one device, 64 copies per list.
List recording retains resources; allocator generations invalidate old
lists. Copy execution is synchronous, with real native Vulkan completion.

Independent PE test loads the DLL, negotiates identity, writes upload
memory, records a copy at Xbox slot 15, executes at queue slot 10, verifies
64 actual bytes from readback memory, checks a 64-bit fence and event,
rejects invalid copy size and checks parent lifetime. Hosted CI pending.

Not implemented: extended device IIDs, general heaps/placement, guest VA,
persistent images and PSOs, general command recording, asynchronous
queues/fences, descriptor/root/shader ABI, present, inline guest list
packet layout or title runtime integration. Those remain V06 blockers,
not work to skip by claiming this bounded fixture is a full device.
