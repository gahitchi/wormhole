# Private texture RPC receive

The normal RPC response path preserves caller memory on incomplete
transport by receiving into a temporary allocation. XG texture readback
already owns a private packet and publishes its bytes to title pages
only after successful complete reception. Use a separate private-output
API for that packet, removing one allocation and copy of up to a full
subresource. All original public-output callers retain their transactional
response semantics. Wire bytes, bounds, channel locking, response status
checks and socket poisoning on incomplete reception are unchanged.
No direct receive into mapped title pages. No new retry after an incomplete
frame. The original guest fixture and production client remain synchronized.

The existing PE RPC fixture additionally exercises direct socket receive
into private scratch with the shared arena temporarily disabled, verifies
byte-exact data and rejects missing output. Hosted and physical evidence
pending. This is not a reduction in persistent VRAM residency and does not
remove the guest packet or the host-side RPC output.
