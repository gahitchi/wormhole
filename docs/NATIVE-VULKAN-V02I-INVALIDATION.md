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
