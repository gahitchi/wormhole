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
