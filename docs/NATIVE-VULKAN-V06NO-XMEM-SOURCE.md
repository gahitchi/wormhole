# V06N/O — Registered VA and read-only staged XMem source

Xbox slots 74/75 register/unregister bounded 64 KiB page ranges and return
non-reused tokens. Slot 44 supports the narrow GENERIC_READ buffer source
profile in a registered range. The PE side acquires actual XMem export
holds, projects subranges in guest order, snapshots bytes immediately
before each synchronous copy submission, and sends them via the shared
arena. No foreign pointer reaches the host. A global invalidation epoch
conservatively retires all prior guest sources; unregister also makes old
sources unusable. Recording rejects retired sources, Execute fails closed
on a retirement before/during submission. The hold lasts through resource
and recorded-list ownership. Callback registration is a single-device
contract and callers must externally synchronize memory writes/remaps and
submission. It is not a concurrent remap protocol.

The independent synthetic XMem DLL returns two real discontiguous Windows
memory runs. The PE guest crosses the page boundary, changes source data
between two executions, verifies both GPU readbacks, checks retirement,
unregistration and balanced holds. Hosted qualification pending.

This is explicit staging for read-only sources, **not** actual imported
or bidirectional shared GPU memory, not GPU VA resolution for shaders,
not writable XMem aliasing or general virtual placement. No support for
slot 133 or GPU address consumers yet. Real XMem and hardware remain
unqualified; fake XMem must never be shipped with a title.
