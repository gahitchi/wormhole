# Compact native projected XG transfer plans

Reuse the pinned TuxBox MipAddresses table instead of expanding up to
1,048,576 merged runs into a Vec<Run> and a second sorted interval array.
The runtime projected mip path now validates the same source alignment,
bounds, sequential destination coverage and merged-run cap, using a
fallibly allocated one-bit-per-byte overlap proof restricted to the
projected span (less than 2 MiB of proof storage). The proof is freed
before Vulkan staging. The immutable compact table is then reused for
direct detiling into staging and checked reverse traversal on readback.
Other explicit-run transfer paths retain their existing contract.

The old expansion could require roughly 24 MiB of run entries plus
16 MiB of interval entries at the cap, excluding vector spare capacity.
These are theoretical metadata bounds, not measured memory savings.
No mip is dropped, no descriptor is narrowed, and no new swizzle math
is introduced. Full native texture backing is still required. Sparse
image residency and live-image eviction remain separate work.

Tests compare the proof to an independent byte oracle and compare
compact transfers to the previous run plan, including a large odd-format
matrix and padding. Existing projected Vulkan mip controls exercise the
new path. Hosted CI and physical qualification pending.
