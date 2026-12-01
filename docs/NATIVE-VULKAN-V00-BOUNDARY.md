# V00 — reference/native boundary review

Reviewed native implementation at 6b061e13e3548dc83e445c91bbc2fc37864820ee
and TuxBox revision 6e2c5dab406139014ed3f710151de023519c4265.
This records observed public source contracts, not actual private binary
qualification. The existing reference backend remains unchanged.

| Boundary | Reference contract | Native implementation | Required closure |
|---|---|---|---|
| Launcher | Private composed engine, shader-preparation modules, isolated backend/prefix/cache selection | Explicit synthetic bundle and separate Wine host | Reconcile actual selected source and provider identities; preserve reference launch |
| PE device | Xbox exports, Xbox COM vtables | Three exported device/debug methods, restricted slot implementations | Compare actual named exports, imports and relevant slots; do not infer signatures from names |
| CPU/GPU process boundary | XMem backing belongs to the Wine guest process | Authenticated loopback messages, fixed-size file-backed bulk transfer | Never treat guest pointers as Linux host pointers; keep explicit ownership and byte transfer |
| Guest physical pages | 64 KiB-aligned backing, hold/release, per-page invalidation | Checked contiguous/scattered runs; global epoch invalidates held view | Reconcile access vs persistent import semantics, precise invalidation and write tracking |
| Shader compilation | Pinned public compiler with native user-data ABI | Local compiler process and checked binary/cache identity | Complete import/license inventory; keep local shader data private |
| Native memory | Vulkan resource allocation and synchronization | Shared BDA arena, placed views, timeline-retired backing | V02 production memory contract and live budgets |
| Presentation | Title window lifecycle | Bounded synthetic X11 swapchain | V06 production window/launcher integration |

## Source-reviewed XMem contracts

Source: TuxBox runtime/xmem/xmem.def,
runtime/xmem/src/physical_pages/backing.rs and tracking.rs, at the exact
pin above. The existing PE bridge (fixtures/xmem-backing.c) obtains
AcquirePhysicalBacking, optional AcquirePhysicalBackingRuns, and
ReleasePhysicalBacking. The provider also obtains
TuxBoxSetBackingInvalidationCallback. The public source confirms the
following distinction, which must be addressed in V02:

- TuxBoxAcquirePhysicalBacking(address, bytes, backing*, hold*) -> i32:
  one contiguous pinned range, 64 KiB aligned.
- TuxBoxAcquirePhysicalBackingRuns(address, bytes, runs*, count*, hold*) -> i32:
  scatter-capable pinned backing, 16-byte run records (u64 address, u64 bytes).
  A persistent host-import hold ends tracking of existing write watches.
- TuxBoxAcquirePhysicalAccess has the same run ABI but is intended for
  short CPU read/write access. It preserves write watches and can represent
  holes by a zero-address run. The caller must report writes through
  TuxBoxNotePhysicalWrite after publishing them.
- TuxBoxReleasePhysicalBacking(hold) retires the hold. A hold is not a
  guarantee that the guest virtual mapping has not been replaced.
- TuxBoxSetBackingInvalidationCallback accepts an optional system-ABI
  function (u64 guest_address, u64 bytes); notification can be page-granular.
- TuxBoxScanPhysicalWrites and TuxBoxNotePhysicalWrite are tracking
  interfaces, not native Vulkan synchronization operations.

Current native writeback uses the bounded backing import path and a global
invalidation epoch, validated against fake XMem. It is not the complete
production CPU-access/watch protocol. V02 must separate temporary access
from persistent imports, explicitly handle unmapped runs, publish writes
with the reviewed tracking interface, and maintain ownership across
invalidation and retirement. Do not silently substitute holes with zero
data unless the reviewed consumer contract calls for it. No actual provider
or title execution is claimed.

## Local inventory required for V00 exit

Use a read-only inventory of the actual private engine (launcher module
hashes, environment-variable names only, DLL hashes, PE imports/exports)
and the exact local Leonida source object (static Python import graph and
license evidence). Inspect locked Cargo package metadata and license-file
hashes without downloading or installing anything. Do not include
private source text, title paths, shader contents, caches, tokens or
environment values in shared output. A static import graph is not proof
of complete dynamic dependency closure; inspect unresolved imports and
dynamic loading separately. A named-export comparison is not proof of
ABI signatures or a successful runtime integration. Selection by
modification time is only a candidate, not an accepted reference identity.

V00 remains open until the inventory is received and reconciled. V01
hardware evidence remains accepted; subsequent implementation starts
with V02 rather than further descriptor expansion.
