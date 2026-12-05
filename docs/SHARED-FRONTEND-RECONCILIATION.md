# Shared frontend reconciliation — 2026-12-05

Base: 477133fe428410ab680b92a10b2080a9869c8b8a. This branch retains the entire
native Vulkan implementation and existing integration tools. The prior
integration/native-vulkan-rtx4050-v07 head is an ancestor (503 commits behind).
The base native CPU/provider check succeeded. No new hardware run or retail
draw admission is claimed.

The TuxBox upstream repository currently returns HTTP 451. This is a blocker
to direct upstream source review and merging. Do not fetch alternative copies
to evade the restriction, publish restricted material, or infer licensing
clearance from the historical Apache notice. Source-level reuse requires
authorized inputs and provenance review. This branch adds independent tooling
only; no TuxBox source is acquired or imported.

## Ownership of shared contracts

| Contract | Existing Wormhole boundary | Consolidation action |
| --- | --- | --- |
| Launch, platform services, CPU execution | integration/tuxbox, integration/wine, native bundle supervisor | Preserve independently qualified reference; select backend explicitly. |
| XMem backing, leases, write tracking | guest/xmem-backing.c, heap_bridge.rs, production_overlay.py | Reuse existing verified memory contract; preserve provider identity. |
| XG texture interpretation | crates/wormhole-vulkan/vendor/tuxbox-xg-layout, xg.rs | Existing reuse; do not reimplement format and layout semantics without evidence. |
| Xbox device ABI, descriptors, command semantics | guest/xbox-native-provider.c, rootsig.rs, retail_descriptor.rs | Compare named exports and ordinals first; verify signatures and slots separately; then extract shared semantic contracts. |
| RDNA2 decode and shader metadata | compile_rdna2.py, compile_fspx.py, shader_reflection.rs | Retain verified compiler interface; do not duplicate decoding solely for Vulkan. |
| Native execution | persistent.rs, commands.rs, gpu.rs, memory.rs, texture.rs | Retain native Vulkan execution, lifetime and performance work. |

Existing source and binary audits are the baseline, not a declaration of full
compatibility. Never route individual calls between incompatible backend
objects, mix descriptor/cache namespaces, or replace a working provider in place.

## First implemented gate

Run the offline comparison on two independently authorized provider DLLs:
    python3 tools/native-vulkan/reconcile_backend_exports.py --reference /path/to/reference.dll --native /path/to/native.dll

It reuses the bounded PE parser already in Wormhole, reports common exports,
missing names, ordinal conflicts, aliases and forwarder presence. Exit 1
indicates a static reconciliation blocker, not a failed GPU test. Exit 0
does not establish ABI equivalence. No file is written; output may be kept
privately. The comparison does not retrieve sources or load DLLs.

Synthetic regression:
    python3 -m unittest discover -s tools/native-vulkan -p test_reconcile_backend_exports.py

Next gates: authorized reference provenance; signature/vtable/ownership
comparison; shared semantic abstraction with independent negative controls;
matched reference/native synthetic readback; physical qualification on the
target RTX 4050. Keep raw title data and private receipts outside Git.
No fallback or new runtime admission is enabled by this change.

## Shared resource contract extraction

The independent frontend_resource module now owns resource identities and
view-shape/range validation. The existing retail_descriptor adapter re-exports
its types (preserving type identity and public paths) and calls the shared
validator. Logical/physical binding coordinates, root-constant constraints,
epoch checks, pin ownership and device-specific uniform limits remain in the
adapter. Numeric format tokens must be normalized by a backend before comparison.
This is an actual native-side refactor, not a reference-provider import.

The dedicated shared-frontend CI runs the existing PE and reconciliation
regressions plus a standalone Rust harness compiling the real shared module
and retail adapter together without external source downloads or GPU access.
It does not establish full crate or physical GPU qualification. Prior accepted
runtime receipts remain tied to their original revisions.

## Shared root-signature semantics

frontend_root owns the existing RTS0 1.0/1.1 wire decoder, table spans,
logical register resolution, stage visibility and bounded retained-root
metadata cost. The native rootsig adapter re-exports its prior public
types/functions and retains native descriptor coordinates, physical
argument placement, inline compute policy and graphics-specific lowering.
The moved implementation is unchanged apart from module visibility.
No new flag combination, root type, shader or descriptor is admitted.
The shared root module is compiled independently in CI; the native crate
also runs its existing rootsig tests to check integration. Root metadata
acceptance does not imply executable backend equivalence.

## Finite logical descriptor ranges

The shared frontend now resolves finite table extents, including register
space, stage visibility, ambiguity and unbounded ranges. The native adapter
continues to impose its existing 128-element snapshot limit. No physical
SGPR mapping, heap capacity or new execution policy is inferred. Fixed a
borrow-checking issue in the new shared root regression; no production
runtime behavior is changed by that test correction.

## Logical descriptor materialization boundary

The shared frontend owns descriptor classes, source-kind compatibility,
explicit inline constant policy and contiguous logical table-array
validation. The native adapter calls this implementation for every element
while retaining cross-stage physical coordinate alias checks and native
snapshot limits. Shared validation is not authorization to create a GPU
pipeline or reinterpret a physical guest descriptor offset. Independent
negative controls cover discontinuous arrays, address/image mismatches,
inline constants and missing array origins.

## Integration of latest first-draw work

Merged the independent graphics candidate 7df7ba94ec347f31462986ec6c912276798ac8a5
(includes 21e8a36 and 7df7ba9) after verifying disjoint changed paths from
the common 477133f base. Preserve both parent histories. These changes
decouple the evidence file budget from observation eligibility and deduplicate
immutable diagnostic shader pairs under an unchanged bounded budget.
This does not make an observation pipeline executable.

Enable the existing V07 general-engine CI on the shared integration branch
in addition to the standalone contracts CI. Both exact merged-revision
results must be checked before physical requalification. The existing
hardware observer requires the matching host and guest binaries, private
authorized inputs and explicit initialization permission. First ordered
descriptor observation, actual executable draw/readback, presentation and
interactive gameplay are separate gates; a diagnostic stop is not a pass.
Upstream reference source remains unavailable and no source import is made.

## Native depth/storage transfer foundation

The integrated physical run reported all candidate hardware controls passing,
11,153 diagnostic PSOs and a stop before an executable draw. The remaining
allocation request has depth format 19 and flags 0x80300006. Combined depth
and stencil formats lack storage-image support in the supplied device dump.
Do not treat the raw flags as an ordinary attachment or fabricate success.

The native backend now shares the four depth families with a checked
per-aspect buffer layout and implements ordered two-way aspect transfers
for explicitly transfer-enabled internal single-sample depth images. Native
image creation verifies physical transfer features and retains real memory
accounting. Existing guest admission, allocation and image usage are unchanged.
The software GPU test covers all four families, two directions, padding,
uninitialized reads, short buffers and exact depth/stencil data. The internal
buffer representation is not the Xbox XG layout. Shader-side view/plane
semantics, GPU storage writes, ownership tracking and raw flag meaning
remain unqualified; no new title allocation is admitted.

## Synchronous depth/storage ownership

An internal owning pair now reserves attachment and buffer backing through the
existing native allocators, rolls back a failed second allocation, tracks
which representation is authoritative, skips redundant copies, and marks
failed attempted writes/transfers poisoned. The exclusive Store borrow keeps
handles internal; close drains and retires both allocations. The new GPU
control checks attachment clear, GPU buffer zero, actual independent
attachment readback, repeat clear and three coherence transfers per family.
This deliberately does not admit raw flags, guest resource creation, shader
UAV access or asynchronous ownership. It is an executable native control,
not a claim of retail draw or gameplay qualification.

## Depth storage partial-write execution contract

The owning depth pair exposes a private synchronous storage-write boundary.
Partial writes import authoritative attachment data before invoking the writer;
all writes drain before publishing authority, and failures poison the pair.
A separate synthetic Vulkan compute pipeline uses the actual storage buffer,
writes only depth words, and imports into the real attachment. Independent
readback verifies changed depth and preserved stencil across all four families.
The compute pipeline is test-only; the generic writer boundary is internal
production code. No new Xbox descriptor, raw flag or guest allocation is
admitted. The next step requires evidence for the original console resource
semantics and a physical hardware run of the qualified controls.

## Persistent depth/storage resource registry

The native Store now maintains bounded independently identified depth-storage
pairs across session operations. Actual VkImage and VkBuffer requirements
are queried without reserving memory; both allocations use normal budget
admission. Internal backing IDs are protected from ordinary destruction while
parked, and the memory audit checks the retained pair members without double
charging. The new control verifies separate calls, independent contents,
non-reserving queries, stale ID rejection and retirement. These are native
requirements for two allocations, not an Xbox heap-footprint answer. Raw
0x80300006 meaning and guest descriptor lowering are still unresolved. No
new guest RPC or game allocation is admitted.

## Versioned native depth/storage protocol

The persistent pair is now connected to the native provider and authenticated
host protocol through opcode 122, version 1. It is explicitly disabled
unless WORMHOLE_NATIVE_DEPTH_STORAGE_CONTROL=1. The normalized wire supports
requirements, committed pair creation, clear, zero, synchronization, bounded
readback and retirement. It accepts no console flags and returns separate
physical requirements rather than a guest heap footprint. A standalone client
checks disabled mode, malformed versions and sizes, invalid formats, pair
independence, stale IDs, and a real 2560x1440 format-19 native requirements
query; it may require a particular discrete GPU. No game inputs are used.
Guest COM allocation and descriptor lowering are still deliberately unchanged.
The control gate is not a security isolation boundary between trusted RPC
operations; it is not intended for mixed ordinary and pair access to guessed
internal handles. No retail resource or gameplay admission is claimed.

## Full-size native depth/storage control

The existing opt-in normalized protocol adds bounded range readback (command
8), validating the complete interval before synchronization or publication.
The qualification client can now create the actual 2560x1440 native pair
under an explicit 128 MiB budget, clear both aspects, sample their first and
last values, zero storage on GPU, import into the attachment, and retire.
Overflow, out-of-range, oversize, uninitialized and stale requests are
rejected. This checks physical allocation and transfer at the observed size;
readback samples are not an exhaustive pixel comparison. No raw console flag
mapping, guest allocation return value, or retail draw is authorized.

## Reuse-first integration pass

See [REUSE-FIRST-RECONCILIATION.md](REUSE-FIRST-RECONCILIATION.md) for the branch inventory and selective import decisions. Preserve the full-size native RTX 4050 receipt separately from retail admission.
