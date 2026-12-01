# V04 native submission replay foundation

The bounded existing wire supports opcode 16 explicit conservative memory
barrier (handle, offset, size), 17 end submission, 18 require host wait
at the preceding boundary, and 19 translated compute fixture dispatch
(handle, byte offset, wave 32 or 64). Remaining fields reserved zero.
Reference execution ignores barriers, preserves operation order, and checks
the known translated fixture outputs. Original wire packets implicitly
form a single submission; old receipts are unaffected in meaning.

Native execution allocates one VkCommandBuffer per batch, records all
resource operations in order, preserves resources/pipeline cache across
batches, submits with an explicit same-timeline previous-value dependency
and observes completion at requested host waits plus final readback.
Explicit barriers use conservative global synchronization2 memory
dependencies (including aliases). No multi-queue scheduling or optimal
state-specific barrier mapping is claimed. The host waits do not expose
a live guest API. V04's recording layer supplies state/lifetime checks.

Translated dispatch accepts only the known independent full-ABI compute
fixtures, using a checked backing-relative offset and actual buffer
device address. The physical arena is still bounded, not the title's
process-wide VA. Feature and floating-point controls remain strict.
Public software CI runs original batch work; target GPU qualification
must combine binary-origin translated dispatch with recorded lists.
