# V02I — selective guest mapping invalidation

Replace the single global backing epoch with an intrusive registry of
page-aligned watched intervals. Register before acquisition, retain the
watch for a virtual resource's lifetime, detach before freeing it.
Registration uses a temporary stack watch. The callback retires only
overlapping intervals, including aliases of the same guest range;
malformed notifications retire all watches. No heap allocation, RPC
or XMem calls occur under the registry lock. Process-wide callback
subscription is retained until the last participating device closes.
New resource creation after invalidation gets a fresh watch; retired
resources cannot be reactivated. Batch validation checks participating
resources instead of a global epoch.

The initial registry performs an O(live watched intervals) scan per
notification, deliberately favoring bounded lifetime correctness over
an unmeasured complex index. This is guest-range tracking, not a physical
alias index or proof of coverage of every XMem remap path. External
synchronization of CPU writes/remaps and submissions remains required.
The watch prevents stale reuse, not atomic rollback of a concurrent
writeback. Sparse pages and replacement of recorded mappings remain
unsupported. Host memory objects and shaders are unchanged.

The independent PE test checks disjoint, overlapping, adjacent, fresh
and malformed intervals. The existing native XMem copy fixture receives
a disjoint notification before two GPU copies, then an overlapping
notification that must reject a new command. V02H lease and write
tracking markers are retained. Hosted and actual-provider qualification
pending. No title execution.

## Physical acceptance (maintainer receipt, 2026-12-01)

Revision 759a8a3a579b812109bcea074254cc46d785c24c passed foundation
46721636356 and compiler 46721636403. The focused RTX 4050 (10de:28e1)
receipt reports exit 0, legacy read/write and temporary access read/write
4/4, the mapping controls, selective invalidation, 8 balanced temporary
leases and 2 writes/64 bytes. Peak sampled temperature 51.57 C. Host
SHA-256 f4874739b04adb692041b4f0ffb27d7fb54c5f8153d954102c9ba1e2f1c28a37,
PE provider 1d308e2a9e2cafc3138eb7edd9e554138c6d048e522a8bef5fc35a0a450c4c48.
Accepted for synthetic XMem backed by actual Vulkan, not actual XMem or
title behavior. Supersedes earlier pending status.

## V02J actual-provider fixture

Add xbox-xmem-real-guest.c for a bounded isolated actual-provider test.
Allocation/map/free and virtual reservation contracts were checked against
TuxBox 6e2c5dab406139014ed3f710151de023519c4265 (xmem.h,
physical_pages.rs, tests/physical_backing.rs, virtual_memory.rs).
Three tokens, two mapped pages, one unmapped page. Cross-page CPU data
read twice through Vulkan, writeback and alias read in order, two guards,
hole and retired pool rejection and cleanup. Write-watch availability
and observed marks are diagnostic, not yet a full tracking gate.
Use the known local XMem binary from the V00 inventory in an isolated
directory; no fake XMem, title files or live prefix. No remap callback or
general shader-write claim. Fixture qualification pending.

## Actual XMem dense staged acceptance (maintainer receipt, 2026-12-01)

Native 759a8a3a579b812109bcea074254cc46d785c24c, fixture
db8eb55f18c4ba0bb18f5850bb431614c960fcec, physical NVIDIA 10de:28e1,
actual XMem SHA-256 f261071a6334e593c4c8aad26c191c67b89bb7dc8475a963aea9a6b99afe2f17.
Exit 0, actual_xmem_verified=true, title_execution_verified=false.
Two mapped pages and one hole, 128 bytes across two read snapshots,
64-byte writeback and ordered alias read, two guard bytes, hole and
retired-pool rejection, cleanup. Host/provider hashes unchanged from
accepted G-I receipt. Watch diagnostic available=1 rearm=2 marks=3;
not a clean tracked-range result. No clean-page upload elision authorized.
Actual selective remap callbacks, true physical alias mapping, sparse and
shader-write coherency remain open. No title execution. Proceed with live
budgeting while retaining these explicitly scoped V02 requirements.
