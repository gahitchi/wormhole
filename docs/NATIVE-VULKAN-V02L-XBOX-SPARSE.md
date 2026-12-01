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

## Physical acceptance (maintainer receipt, 2026-12-01)

Fixture 4f96153ee182c234a382f667f2ec96084651e729, native sources
9fdaa70c73e9e3ba3b8a946395f9cab9ee7091e9 verified unchanged.
10de:28e1 exit 0; three mappings, retained bytes 64, hole rejected,
heap retained, cleanup. Host SHA-256
3b13452961675c10de61b4325a20ec6196b53841d086fb2312884dcac4227bdb;
PE provider SHA-256
605af4c19ee8f3c8a8c66b9248f18b2da58b2241c4ee57a5690c6d6166f6f233.
No title. Temperature samples are contextual, not isolated benchmarks:
maintainer reports concurrent Roblox activity during some earlier tests.
Compiler workflow 46729679475 failed fetching pinned Leonida source,
not compiling shaders; no change of compiler pin authorized.

## Contiguous tile batching follow-up

RPC 51 maps or unmaps a contiguous region of 1–64 pool-owned tiles
with full preflight and one vkQueueBindSparse operation. No replacement,
multiple disjoint regions, or simultaneous aliases. Guest refs change
only after confirmed host success. Single-tile requests use the same
new batch path. Qualification pending; previous single-tile receipt
applies to the previous implementation. No MakeResident/Evict claim.

## Contiguous batch physical acceptance (maintainer receipt, 2026-12-01)

Revision 1b22794ff6c1784f516c3da32253a3af0cf9d016; NVIDIA 10de:28e1,
exit 0. Three two-tile batches (six tile operations) with one submission
per batch, byte-exact 64-byte remap, retained heap and hole rejection,
cleanup. Host SHA-256 6f6146b5e0e7aa10dc68099854ce7cd6fb7d42adb41a37b0696965fd84d75d7e;
provider SHA-256 22486ef5d6666c2a499b7927c170036e3dc7731fb7ab65ebb73c37b0a480e384.
Foundation run 46730497211 passed. Compiler 46730497600 failed; inspect
its error before assigning a cause. No title or general residency claim.


## V02 runtime-sized sparse resources and descriptor arena follow-up

The configured runtime resource limit now bounds individual reserved
buffers and tile pools (up to 1 GiB); aggregate logical and physical
admission remains active. Smoke sessions retain the old 4 MiB host cap.
Guest reserved-buffer heap-reference storage is allocated to match its
extent. Preflight and publication touch at most 64 selected tiles per
mapping request, independent of total resource size. Duplicate virtual
tiles remain invalid, including indices above 63. No implicit replacement,
simultaneous aliases, sparse images, shader access, or general residency
is added. Virtual reservations still count against the logical budget.

Host and Xbox fixtures extend the existing disjoint/remap workload to
68 virtual and 66 physical tiles in runtime-budget mode; test high tile
indices and retained bytes, hole rejection and cleanup. New qualification
is pending; earlier physical receipts remain evidence for their exact
revisions, not proof of the expanded path.

The same V02 memory work removes the 64 KiB backing reservation for each
32-byte V06 raw UAV table snapshot. The existing timeline-retired device
arena allocates 32-byte aligned slots, charges the actual logical bytes,
and rejects destruction of referenced resource backing. Snapshot uploads
now happen in the consuming ordered command buffer after preflight, with
a transfer-to-consumer memory barrier and zero extra queue submissions.
The compiler CI gate checks two snapshots, 64 uploaded bytes and one
consuming submission. Portable allocator test checks 256 compact slots,
alignment and retirement. This retains record-time descriptor capture,
not general execute-time heap visibility. No measured latency, VRAM or
title performance claim; hosted and physical acceptance pending.
