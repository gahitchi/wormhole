# Accepted V05D2 compressed image receipt

User-provided output at d97d3830e8c221ee2ec5c984e6b2646de67748c7,
receipt /home/blob/wormhole-native-v05d2.eKbPM5N5.
RTX 4050 10de:28e1; integrated CI 46634624576 succeeded.
Five persistent images, six subresources, three sampling draws,
two submissions, 49 commands, 320 checked bytes, 860 logical bytes,
4800 explicit allocated bytes, one pipeline, elapsed 4661209 ns.
BC1 and BC3 exact endpoints, transparency, edge blocks, small mip,
pitched compressed rows and six negative controls passed. Zero validation
errors. Accept narrow gate, no repeat hardware test needed.

## V05D3 layout integration

Imported pinned Apache-2.0 TuxBox xg-layout source and upstream tests.
Original blob identities verified for unchanged files; three files only
replace Windows HRESULT imports. License and provenance retained.
Native wire image declaration 5/event 41 final field: 0 no XG mapping,
256 linear, 261 4 KiB tiled, single-sample color. This layout describes
the separate guest buffer, not the Vulkan optimal-tiled image.
Wire 28: image/mip/layer, source buffer handle, destination buffer handle,
two reserved zero. Event 48 prepends command-list identity, one reserved
zero. Source must cover the entire XG plane; destination is tightly packed
selected subresource; use existing buffer aliases for offsets. Source and
destination ranges may not overlap. V04 requires COPY_SRC/COPY_DST.
Checked MipAddresses runs cover the destination exactly, remain in the
selected plane range, and cannot overlap; bounded run count.
Real Vulkan buffer copies perform the detiling, then existing buffer-image
upload can populate a native image. CPU reference uses same plan with
separate known-address controls; no claim of independent hardware
measurement of Xbox addresses. No host mapping or CPU pixel expansion
during detile GPU work. Packed 4 KiB tail supported only for plans whose
ranges validate. No 64 KiB, metadata, depth, MSAA, volume or tile writeback
integration yet. No title claim.
