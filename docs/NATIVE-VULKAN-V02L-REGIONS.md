# V02L — disjoint sparse mappings and interoperable transfer heaps

RPC 58 preflights up to 64 disjoint regions of one reserved buffer, checks
virtual duplicates, physical duplicates, occupancy, bounds and alignment,
and performs one queue sparse bind. Mixed unmap and map are allowed only
for disjoint virtual intervals and currently free physical tiles; moving
a previously occupied tile in one call or replacing an existing binding
is not supported. RPC 51 shares this path. Guest UpdateTileMappings
flattens region and range arrays in declared order, coalesces contiguous
runs, supports NONE, NULL and SKIP in the bounded linear-buffer profile,
and publishes heap references only after successful host completion.
REUSE_SINGLE_TILE, box, implicit arrays, simultaneous alias and
CopyTileMappings remain unsupported. Contract checked against pinned
TuxBox commands/tiles.rs. Queue error handling remains fail-fast.

RPC 57 binds an ordinary transfer-only VkBuffer view to an unused
interval of a tile pool, validating actual memory requirements and
dedicated allocation constraints. A pool can now contain ordinary
placed and reserved-buffer views at once. Sparse and ordinary views
exclude one another's occupied physical intervals in both directions.
No extra VkDeviceMemory allocation, no CPU map or GPU address, no
simultaneous aliases. Guest retains pool references for ordinary views;
the host rejects pool destruction while any view is live. Existing
non-sparse heap/arena and committed paths are unchanged. This bounded
profile excludes shader-addressable ordinary views, so it is not full
general heap interoperability. Compilation and physical tests pending.
