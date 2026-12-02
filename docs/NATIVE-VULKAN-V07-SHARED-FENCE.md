# V07 shared fence candidate

This candidate addresses the reported CreateFence(SHARED) rejection on the
last published source. It is not based on Codex's local c99a092 checkpoint,
which was unavailable on GitHub at the time this branch was created.

## Implemented scope

- Private fences remain heap-backed. SHARED fences allocate an unnamed
  Win32 section. Internal export and reopen use real DuplicateHandle and
  MapViewOfFile; an external handle can outlive all fence wrappers.
- The state contains no process pointers. A non-recycled device domain,
  process ID and process creation time identify the supported same-process,
  same-device session. This is not a security boundary inside that process.
- Aliases share completed value and a bounded 64-entry pending signal FIFO; one process-local lock
  serializes their access. Guest fence values can rewind independently of
  monotonic native timeline tickets. A GPU signal is published only on
  observed completion or successful wait on the actual native ticket.
- Unsupported flags, other device domains, unrelated handles, retrograde
  native-ticket insertion and CPU signals competing with pending GPU signals
  reject explicitly. Capacity exhaustion returns E_OUTOFMEMORY without
  dropping queued signals. No desktop graphics fallback is introduced.
- Known pending native tickets support bounded asynchronous Win32 event
  registration through the reviewed fence slot 9. A worker retains the
  fence/device and module, duplicates the event handle, and signals only
  after the native wait succeeds. Unknown future signals still reject.

## Qualification

The independent PE fixture tests deterministic completion/failure controls,
64-bit values, rewinds, concurrent alias access, Win32 duplicate/open/close
lifetime and a genuine one-MiB Vulkan copy with a signal and wait through
different queue/fence wrappers. A gated mock timeline also exercises the
actual asynchronous provider worker, including no premature notification,
caller handle closure and fence release before notification. Ordered FIFO
controls force multiple incomplete tickets, repeated tickets, guest rewinds,
failed waits, wraparound, capacity exhaustion and stale waiter retirement.
The native copy fixture additionally signals twice on a single native
ticket. These tests do not establish multiple physical GPU submissions.
Hosted software Vulkan is not physical GPU
acceptance. The fixture includes the provider source to call internal handle
helpers without inventing public Xbox ABI slots.

## Remaining integration

This is not a full shared-fence implementation. Public Xbox export/open
vtable signatures and slots are unverified and remain unassigned. The
existing one-in-flight native scheduling model does not yet support general
future queue waits, multiple in-flight native batches, event
registration before a satisfying signal exists, stable CPU completion
address, cross-process or
cross-adapter fences. Such requests must not be reported as successful.
The hosted fixture exercises only a known pending ticket or a completed
fence. Distinct guest queues are not evidence of distinct physical queues.

Reconcile these changes with the published local checkpoint, retain its
Device11 and package mapping changes, and validate on the target GPU before
admitting the new provider. No title input is needed for hosted CI.

## Deferred queue dependency candidate

The provider now accepts queue waits for not-yet-signaled fence values and
retains subsequent queue operations in a bounded per-device cooperative
scheduler. It drains on queue/CPU signal and execute entry points; it never
sends unknown tickets to the host. Deferred command lists own snapshots and
references, and allocator reset rejects until deferred execution retires.
Hosted qualification must prove real copy data remains unchanged until the
producer signal, then validate a chained queue signal and list reset.

This is not a general asynchronous scheduler: known native waits can block
the caller, the host still runs one in-flight batch, tile updates/present
behind a pending dependency reject, deferred XMem copies reject, and unresolved
cycles are not detected. Pending operations retain queue/device references
until resolved; shutdown/cancellation and independent hardware progress still
require implementation. No physical GPU or title acceptance is claimed.

## Native submission ring candidate

The copy-only asynchronous RPC path bypasses the blanket host drain and
uses four individually resettable Vulkan command buffers. Each slot is reused
only after its previous timeline ticket completes. Explicit waits retire only
through the requested ticket. CPU access, resource destruction, sparse
operations, presentation and synchronous compute/graphics retain full drains.
The host still uses one physical VkQueue, with a monotonic timeline and
ordered submissions; multiple unretired tickets are not evidence of physical
parallel execution. The guest fixture submits seven copy batches, verifies
future-ticket rejection, intermediate waits, ring wrap and readback bytes.
CI gates on the actual ring-depth and slot-reuse receipts. Physical device
acceptance and broader async command submission remain outstanding.

## Banked asynchronous compute candidate

Opt-in WORMHOLE_NATIVE_ASYNC_COMPUTE=1 admits non-inline compute queues
with compute/copy ordered packets to the same four-slot native submission
ring. Opcode 59 returns a real native timeline ticket. The mapped root UBO
now contains four 64-entry banks; a bank is writable only after its owning
native ticket retires. Synchronous resource operations still fully drain.
Inline roots, image work and production MVP profiles remain synchronous or
reject this experimental flag. No cross-device execution is introduced.
The focused independent SPIR-V qualification submits seven batches with
seven distinct addresses, checks 448 output words, fence completion and
ring wrap under hosted Vulkan. It is not translated-title qualification.

## Future fence event registrations

The provider now accepts event and synchronous CPU completion waits before
the target signal is submitted. The process-local registration list uses a
never-reused fence identity shared by aliases (section layout version 3).
A matching signal atomically assigns either an already-completed condition
or the actual native ticket, including transient values that later rewind.
Unknown targets sleep on a condition variable without RPC or a held fence
lock. The existing worker owns its duplicated event and fence/session.
Focused controls qualify alias identity, unrelated fence isolation,
registration cancellation and rewinds; the gated worker and actual Vulkan
roundtrip both register before the GPU signal is submitted.
Unresolved waits still retain their backing indefinitely; process shutdown,
full device-loss notification, and public cross-process handles are not
implemented. The synchronous wait has no independent timeout, as intended
for a blocking completion API.

## Asynchronous inline compute candidate

The existing opt-in async compute RPC now admits inline root packets (tags
42/43) without descriptor table uploads. The host validates every argument,
uses the ticket-owned UBO bank for arena addresses, and records the inline
constants directly into each command buffer. The PE provider automatically
keeps table-backed dispatches on the synchronous path and the host rejects
asynchronous table uploads independently. Synchronous resource destruction
and CPU access still drain the timeline. A focused translated synthetic
shader test uses the pinned public Leonida compiler, submits seven batches
with fourteen distinct constants, and validates all 896 output words,
ring wrap and actual fence completion under software Vulkan. No physical
GPU or retail title execution is claimed; MVP opt-in remains blocked.

## Asynchronous descriptor-table candidate and independent qualification

Immutable table snapshots can now use the same ordered GPU batch as their
consumers. The host records descriptor writes with the existing transfer-to-
shader dependency and the single native timeline orders reuse across batches.
Conflicting bytes for a single snapshot slot within a batch are rejected.
All table allocation/destruction and CPU accesses still use full drains;
this is not a general asynchronous allocator. A seven-list pre-recorded
fixture alternates two destination offsets, mutates source descriptors and
checks 448 readback words and actual fence completion through ring wrap.

The prior translated inline CI (46925635354) failed fetching the pinned
Leonida revision because the remote requires authentication. The revised
hosted gate deliberately uses independently compiled GLSL for inline/table
semantics and a strictly exact-input, software-only compiler-interface
fixture. Its receipt explicitly says translated_shader=false. It does not
replace or validate the real translator. The translated fixture from the
previous workflow must still be run with an authorized local pinned checkout
or equivalent provenance-verified compiler. MVP profiles remain synchronous.
