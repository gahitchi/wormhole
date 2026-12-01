# V02L — initial Xbox reserved-buffer bridge

Pinned upstream device.rs and device/reserved.rs slots 30 and 42,
commands.rs queue slot 8 and commands/tiles.rs update signature. Enable
both WORMHOLE_NATIVE_SPARSE_BUFFERS=1 (host) and
WORMHOLE_NATIVE_XBOX_SPARSE=1 (guest). Explicit buffer-only heaps in this
profile allocate tile pools at creation, using a temporary matching
sparse-buffer requirements probe; ordinary placed heaps are unsupported
in this opt-in profile, and remain unchanged when disabled. This avoids
duplicate physical backing or deferred heap allocation failures. Reserved
buffers are limited to 4 MiB, COMMON, row-major, no shader flags.
Tiling query reports one linear 64 KiB tile subresource. Queue update
supports exactly one linear tile and NONE/NULL range flags, no replacement,
copy mappings, alias, multi-range or texture mapping. Resource holds a
COM reference to each mapped heap; release mapping after successful
host unbind and release all refs after native reserved-buffer destruction.
Copy-list recording and submission both reject holes. No map to CPU,
shader addresses, or guest MakeResident/Evict success claimed. Host
and guest tests pending; preserve baseline when opt-in disabled.
