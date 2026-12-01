# V02L — heap-owned sparse tiles

The independent-page sparse host profile was physically accepted at
b9e7cdb. The next step separates backing lifetime from virtual mapping:
one bounded tile pool VkDeviceMemory allocation, multiple 64 KiB tile
offsets. Pool creation selects the memory type of a compatible sparse
buffer, and charges physical and logical caps once. Mapping references
the pool and tile index rather than allocating another page. Unmapping
or destroying a sparse resource releases the mapping reference but
preserves the pool allocation. Pool destruction while mapped rejects.
No simultaneous aliases or replacement of an existing mapping; no
sparseResidencyAliased feature assumed. All bindings are ordered with
the existing timeline. RPC 48 creates pool, 49 maps tile, 50 destroys
pool. Existing 46 unmaps either kind of page. Keep ordinary buffers
and the existing independent-page API unchanged.

Focused physical test checks duplicate, out-of-range and occupied
mappings, rejection of mapped pool destruction, byte retention across
unmap/remap and across resource destruction/recreation, isolation of
two pool tiles and final cleanup. Retention across remapping remains
a qualification requirement, not an accepted result. No full guest
MakeResident/Evict, UpdateTileMappings, heap aliasing, sparse texture,
shader or title claim. This is a prerequisite for the reviewed Xbox
reserved-resource/queue tile-mapping ABI. Bounded test only.

## Physical tile-pool acceptance (2026-12-01 maintainer receipt)

48fbae0c3a33bd9b88d3c96b6f773b2ae56543ad, 10de:28e1, exit 0.
Four maps/releases, 192 retained bytes, 128 KiB backing pool, exclusive
mapping and mapped-free rejection, stale pool rejection. Host SHA-256
6d33774308d5fdbebe8cc51fe7d8630cf97590f7019640f64e58f92377b927e4;
host log 811c428726302a70497455f981de7433d4bb0fb9516da07ab31c8cfd21ff7094.
Accepted for exclusive native transfer-only tile pools. No title or Xbox ABI.
