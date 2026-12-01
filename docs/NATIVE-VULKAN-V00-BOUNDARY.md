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

## Local inventory reconciliation — 2026-12-01

Maintainer-supplied read-only inventory confirms the exact Leonida tree and
translator blob above, a 7,692,883-byte tracked tools subtree (244 top-level
Python modules), and a static reachable graph of 16 modules from the compiler
and decoder entrypoints. No unresolved non-stdlib imports, AST parse failures,
or recognized dynamic-import calls were reported by this scoped scan.
Root LICENSE SHA-256: 3972dc9744f6499f0f9b2dbf76696f2ae7ad8af9b23dde66d6af86c9dfb36986.
The reachable module header scan found no SPDX tags; retain root license and
review attribution/derived tables separately before distributing compiler code.
This is not proof of all dynamic or external dependencies.

All six exact locked registry dependencies had cached package metadata and
license-file hashes. Reported SPDX expressions:

| Package | License expression |
|---|---|
| ash 0.38.0+1.3.281 | MIT OR Apache-2.0 |
| cfg-if 1.0.5 | MIT OR Apache-2.0 |
| libloading 0.8.9 | ISC |
| windows-link 0.2.1 | MIT OR Apache-2.0 |
| adler2 2.0.1 | 0BSD OR MIT OR Apache-2.0 |
| miniz_oxide 0.8.9 | MIT OR Zlib OR Apache-2.0 |

These are maintainer-reported local metadata, not independently authenticated
registry archives or a redistribution clearance. Keep corresponding notices
and texts in a release review. Private launcher module hashes and environment
key names were collected locally; no private paths, source, values or binary
hashes are published here. The selected candidate was chosen by modification
time, not qualification identity. Its PE import inventory confirmed D3D12 and
DXGI dependencies, but the original objdump text parser returned an empty
named export list despite finding an export table. That is inconclusive, not
proof of missing exports. XMem and XHTTP were absent at the assumed candidate
paths. Repeat only the provider metadata inventory using a checked PE parser
and independent known build-directory selection. V00 provider reconciliation
remains open; do not promote V02 based on this partial receipt.

## Corrected PE inventory — D3D12 accepted, XMem pending

The second maintainer-supplied inventory was truncated at its beginning.
Three complete x86-64 PE32+ D3D12 records were independently parsed from
its intact suffix. Each contains 55 named exports, no ordinal-only exports,
no required device/debug exports missing, and identical name/ordinal/forwarder
maps across three distinct binary identities. Xbox create-device is ordinal
13, get-process-debug-flags ordinal 15, set-process-debug-flags ordinal 16.
The earlier empty export result is superseded. These are reference candidate
metadata, not a selection of a qualified production binary. The complete
reference surface includes other memory, cache, presentation and GUID exports;
track their implementation/selection requirements in the appropriate V02–V06
milestones rather than assuming the three native smoke exports are sufficient.
The actual XMem export inventory was not present in the intact suffix. Only
that missing evidence needs to be collected; do not repeat compiler, license
or D3D12 inventory. No executable loaded and no title authorization.

## Final XMem inventory and V00 disposition

Three complete x86-64 PE32+ XMem records from the maintainer's third inventory
have distinct binary identities and identical named export maps: 53 named
exports (36 XMem exports and 17 TuxBox extensions), no ordinal-only exports,
no required names missing. AcquirePhysicalAccess=37, AcquirePhysicalBacking=38,
AcquirePhysicalBackingRuns=39, NotePhysicalWrite=43, ReleasePhysicalBacking=46,
ScanPhysicalWrites=47, SetBackingInvalidationCallback=48,
ValidatePinnedPageMappings=50, WatchHeldPages=51. The prefix of the pasted
inventory is truncated; the three complete records are sufficient for this
interface inventory, not for identifying every local build. The provider
shared across several known reference candidates also contains these exports.

V00 architecture and source-inventory gate is accepted. V01 prior physical
acceptance is retained. Proceed to V02; actual XMem behavior and exact
production launcher selection remain explicit later gates, as does full
redistribution review. Do not equate exports with ABI execution. V02 first
changes the registration probe to a dense temporary access lease, retaining
old persistent-import resource behavior until its separate integration step.
