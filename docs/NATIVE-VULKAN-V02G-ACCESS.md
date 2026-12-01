# V02G — temporary XMem access at page registration

The accepted V00 local inventory confirms the TuxBoxAcquirePhysicalAccess
export on existing reference candidates. Its pinned source preserves
write-watch tracking, unlike persistent backing acquisition. Slot 74
registration now probes a temporary dense access lease and releases it
before returning, rather than acquiring a persistent import. This is the
first production memory correction, not full V02 closure.

The helper validates 64 KiB alignment, overflow, the existing 256-page
limit, nonzero hold, returned count and exact run coverage. The output
array has one entry of capacity per page; no retry or allocation is needed.
Holes returned by the real access API are deliberately rejected by this
dense-only registration profile. Unsupported exports fail explicitly; no
fallback that silently disarms watches. Existing resource lifetime holds
and read/write staging behavior are unchanged for this increment.

The synthetic PE regression exercises a ten-run temporary lease in one
call, cross-page projection, hole and malformed-run rejection, and balanced
release. Existing V06L and GPU copy controls remain intact. CI pending.
Actual XMem access behavior, per-copy short leases, write notifications,
precise remap validation, sparse pages, allocation/residency and full
hardware acceptance remain open. No title execution.

## V02H — temporary staged copy leases (follow-up)

WORMHOLE_NATIVE_XMEM_ACCESS=1 selects temporary dense access for virtual
buffer creation probes, read staging and writeback. Resource metadata
retains the guest interval, not the acquired host addresses. Copy preflight
uses checked projections and compares simultaneous held source/destination
runs for overlap. CPU upload releases its short lease before sending RPC;
GPU readback completes before obtaining a write lease. Every reported written
byte is notified using its guest VA through TuxBoxNotePhysicalWrite while the
lease is still held; the writeback path refuses an absent notification export.
Legacy resource-lifetime backing remains available for baseline comparison.
The existing global epoch and external CPU/remap synchronization requirement
remain conservative limitations. No general sparse, shader-write, atomic
rollback, async XMem or remap-while-recorded support claimed.
New CI gate checks balanced short leases after each read, cross-page write
notifications, unchanged guards and alias visibility through the actual
native copy path with synthetic XMem. Physical/actual provider acceptance
and V02G/H CI pending.
