# Core consolidation — production interfaces

Base: ef73a01f148af160b184f56e9b1f36c00811e3dd. This workstream does not
replace the D3D12 backend or authorize any new shader semantics.

## First increment
- Registry membership is separated from per-session execution. Opaque IDs
  never reuse; a cloned slot is invalid after close has taken its value.
  Close retains its capacity charge until device shutdown.
- The raster family cache is bounded by both 128 resident families and
  64 MiB retained shader payload capacity. Live families are pinned by
  guest handles; idle families are FIFO pressure candidates. Driver
  pipeline memory is not measured by this payload limit.
- Timeline wait observes the real semaphore counter before blocking.

## Remaining exit requirements
- Cross-queue dependency graph, resource-specific retirement and hazard
  tracking (current queue and synchronous buffer paths remain conservative).
- Unified allocation/ownership accounting for placed, sparse, native and
  addressed resources; residency must preserve exposed GPU addresses.
- General bounded compiler work scheduling, exact persistent cache
  identities and eviction; device-specific driver pipeline cache.
- Device capability negotiation, per-context fault isolation and recovery,
  structured telemetry and end-to-end software plus physical qualification.

This is an implementation checkpoint, not a declaration of full core closure.

## Second increment
- Session initialization is also off the registry lock; an opening capacity
  reservation survives until publication or failure. A poisoned session can
  be closed without enabling subsequent execution.
- Optional host-local driver pipeline cache, keyed by vendor, device, driver
  and pipeline cache UUID, with a validated bounded header and atomic write.
  Set WORMHOLE_NATIVE_PIPELINE_CACHE_DIR to an existing absolute private
  directory. Concurrent writers publish whole files; last writer wins.
- Direct non-BDA owned buffers can retire asynchronously: handle invalidation
  is immediate, memory remains charged until actual timeline completion.
  Addressable/aliased resources still use synchronous safe retirement.
- Added real software Vulkan deferred-retirement and cold/warm driver cache
  controls, plus a CPU cache identity/corruption test. Qualification pending.

## Third increment
- Both runtime shader compiler paths share a bounded process-local
  scheduler. Default concurrency 2, configurable 1..8 via
  WORMHOLE_NATIVE_COMPILER_JOBS, maximum 8 waiting requests and bounded
  admission wait. Cache hits bypass compilation. Both child outputs are
  bounded before parsing and the compute path gains an outer watchdog.
- Added CPU scheduling tests and an independent two-session Vulkan test
  that holds one session lock while exercising the other.
- No within-session parallel compilation, independent GPU queues or
  generic task DAG is claimed.

## Fourth increment
- Pending asynchronous transfer operations record exact direct-owned buffer
  access intervals and read/write intent, retired only from real timeline
  completion. Host access to disjoint ranges or read/read overlap bypasses
  queue waits; conflicting access waits through its latest conflicting ticket.
- Production read/write entry points use this path for coherent non-BDA
  owned buffers. Aliases, sparse or addressed buffers and opaque compute
  remain conservative. No change to GPU barrier or cross-queue semantics.
- Added differential interval tests and software Vulkan readback controls.

## Fifth increment
- Transfer dependencies use VkDeviceMemory identity and physical offsets,
  including placed heaps, arena allocations, tile views and sparse page
  ownership. An 8192-span cap falls back to global dependencies. Binding
  mutation and opaque compute remain conservative; simultaneous sparse
  aliases are not newly admitted.
- Coherent direct CPU access can proceed against tracked copies even when
  BDA is enabled; opaque compute remains a global dependency.
- Eligible non-BDA buffers retire against their actual last conflicting
  ticket rather than the newest queue ticket; independent buffers can
  release immediately. Deferred frees are ordered by ticket, not request.
- New software Vulkan tests cover shared physical backing coordinates,
  addressable-session transfer readback and out-of-order resource retirement.

## Sixth increment
- The existing ordered asynchronous provider accepts validated native
  image transfers and immutable image-table dispatches, including mixed
  transfer/dispatch batches. Image allocations are tracked conservatively
  as whole physical extents (not guessed optimal-tiling byte coordinates).
- Logical-addressing descriptor snapshots contribute their exact uniform
  buffer ranges and whole sampled/storage image allocation spans.
  Physical-addressing compute and over-budget span sets retain global
  dependencies. Existing queue order and barriers are unchanged.
- Images and descriptor objects remain live through the synchronous
  mutation/destruction gates. Submitted initialization metadata describes
  queue-ordered state, not CPU-visible completion. Explicit ticket waits
  or resource-conflict waits establish actual completion.
- New synthetic software controls cover cross-submission image upload/copy/
  readback, invalid whole-batch rejection, and native descriptor-backed
  compute plus readback with unrelated CPU access. No change to guest async
  routing, graphics draw-pool lifetimes or independent queue scheduling.

## Seventh increment
- Corrected the synthetic descriptor test's erased lifetime pin type.
- Descriptor snapshot release waits only through that snapshot's actual
  last-use ticket. Dedicated images invalidate their public handle
  immediately and retain Vulkan backing/accounting until completion.
  Placed images retain their range and wait through their actual last use.
- Independent coherent buffer creation no longer drains the queue in
  non-BDA sessions. Allocation pressure reclaims retired objects in ticket
  order, never evicting live/opaque resources.
- Sorted physical interval sweeps report actual inter-submission hazard
  edges. GPU submissions still run on one strictly ordered queue.
- `wh_native_core_stats_v2(id,out,24)` exposes 24 u64 fields:
  version, logical bytes, allocated bytes, logical limit, allocation limit,
  allocation slots, slot limit, observed completed ticket, pending ticket,
  deferred buffers, deferred images, submissions, async submissions,
  dependency edges, opaque submissions, completion counter queries,
  blocking waits, wait nanoseconds, host conflicts, independent host accesses,
  retire requests, retired objects freed, pressure reclaims, pressure rejects.
  Zero cached completed/pending ticket means unknown/none, respectively.
  This is a local native ABI, not a new guest RPC. Counters saturate.
- Added CPU graph differential and Vulkan asynchronous reclamation controls.

## Eighth increment — opt-in same-family parallel transfer batches
- `WORMHOLE_NATIVE_PARALLEL_COPIES=1` requests a second queue from the
  selected graphics/compute family when available; otherwise stays on
  the existing queue. No ownership transfers or device switching.
- Buffer-copy batches with at least four records and 1 MiB total data may
  split into two halves only after full native preflight and a physical
  interval proof of no cross-half write hazard. Sparse and tile-view
  transfers retain the original one-queue route. All other work stays
  on the existing path.
- Each half waits the previous public timeline ticket and signals its
  own completion semaphore. A primary-queue join waits both signals
  and only then advances the public timeline. Command-buffer bank
  reuse, host hazards and deferred lifetime accounting keep their prior
  ticket contract. Partial submit errors poison the context.
- CPU qualification can exercise the exact split/join submit sequence
  with both logical lanes on one physical queue using `shared-test`
  (CPU-only). This proves ordering/visibility, not concurrent hardware
  execution or a speedup. Two real queues require physical qualification.
- Cross-submission independent scheduling and general graphics/compute
  queue lanes remain distinct future work.

## Ninth increment — explicit managed residency and health inspection
- New native-only wh_native_manage_buffer_v2 enrollment for dedicated
  coherent non-BDA transfer buffers. No enrollment of addressable, aliased,
  raytracing or explicitly residency-pinned resources. No guest RPC change.
- On allocation pressure, after retirement/arena reclamation, choose the
  least-recently-used eligible same-heap backing. A bounded 16 MiB combined
  host snapshot budget applies. Unknown or unfinished access excludes a
  candidate; no prediction of GPU completion. CPU reads/writes work on
  snapshots; fill/copy/image-transfer and ordered submission restore
  operands with the complete operand set protected. No logical data changes
  on unsuccessful restore; residency placement may change on rejection.
- The existing read-only timestamp/copy preflight still requires resident
  resources; native managed callers must unenroll/restore before this
  preflight. Existing guest calls never enroll resources.
- wh_native_managed_stats_v2(id,out,6) gives version, enrolled count,
  snapshot count, combined snapshot bytes, automatic evictions, restores.
- wh_native_session_health_v2(id,out) reports 0 healthy, 1 failed, 2
  poisoned. Inspection of failed sessions is permitted; execution is not.
  It is diagnostic state, not hardware device-loss detection/recovery.
- Vulkan pressure test checks eviction, CPU access while evicted, automatic
  restore, in-flight protection and content/accounting preservation.

## Physical qualification — 2026-12-04
The operator reported 18/18 passing controls, no failures or skips, for
revision `b3223a03dbbe57da17342a3ff08c61e86aca9720` on 10de:28e1.
Two distinct physical Vulkan queues were enabled and both split batches
and dependent fallback passed. See [operator-supplied receipts](../qualification/rtx4050-integration/CORE-HARDWARE-20261204.md).
This is the hardware-qualified synthetic core baseline, not a title-launch
or performance acceptance. Subsequent code revisions need their own gates.

## Tenth increment — mixed queues and guest async admission
- Reuse the qualified two-lane join for asynchronous ordered batches with
  two contiguous runs: native buffer copies and immutable logical-address
  descriptor dispatches. Physical interval conflicts, unknown dependencies,
  sparse/tile buffers, image layout transitions and explicit barriers keep
  the serial route. Existing copy split thresholds are unchanged.
- Opt-in guest `WORMHOLE_NATIVE_ASYNC_ORDERED=1` routes native-only image
  transfers, typed dispatches, ordinary compute and copies through existing
  RPC 59. External backing, draw pools, inline roots, explicit barriers,
  timestamp writes and enhanced barriers stay synchronous. MVP rejects
  the new flag until integrated qualification. Metadata-only submissions
  preserve previous pending queue tickets instead of falsely clearing them.
- CPU policy matrix exercises all 256 boolean combinations and 128 image
  op values; synthetic Vulkan fixture verifies both copy/compute orderings
  and serialized image-readback fallback with actual computed bytes.
- Default behavior unchanged except ticket preservation. Guest execution
  and physical mixed-queue execution require separate acceptance.

## Launch-critical integration
The core runner's exact b3223a0 receipts can now be admitted through
observe_v07_general_engine.py --core-hardware. The input gate validates all
18 local case logs, exact tested source and host binary hashes, GPU identity,
raster/JIT/cache receipts and successful exit. The matching guest DLL is
built in a new private directory, not substituted from another revision.
The original prior-runtime identity checks, guest control, qualified-provider
receipt, and bounded initialization observer remain in effect. The newer
mixed-lane code is not substituted into the already hardware-qualified core.
No title result is inferred from this bridge.

## Launch-critical depth attachment candidate
Operator title observation b3223a0: all prior core and guest microtile
controls passed, six graphics PSO requests succeeded, HDR mip metadata
passed and native mip creation observed; zero presents and zero reported
Vulkan validation errors. First new rejection: format 19, 2560x1440,
single sample, UNKNOWN layout, flags 0x00800002.
The standard native depth format/view path already existed; the high
console bit was the actual admission issue. Its exact metadata semantics
are unverified. Only the explicit candidate build WH_ENABLE_OPAQUE_DEPTH_HINT
normalizes that one observed high bit, for single-sample depth family
resources with the existing supported low flags. No unrelated bit masking,
raw Xbox metadata, CPU depth mapping, depth rendering or shader sampling
execution claims. Opaque addressed resources reject all intersecting
guest-address ownership, including later addressed buffer insertions.
The original native host is unchanged and hardware receipts still bind to
b3223a0; the observer records the separate pinned candidate guest revision,
compiles the matching fixture, checks the original qualification and new
depth attachment controls, and hashes actual DLL/fixture outputs.
The default build continues to reject the unknown high bit.

## Launch-critical integer attachment family
Title observation c1ea812: depth candidate controls passed 16/28/4/36;
title depth allocation format 19 size 31457280 passed; next rejection
format 42 (R32_UINT), 640x1440, UNKNOWN, flags 0x00300005.
Separate format/usage capability from clear union: 18 registered signed
and unsigned integer color formats can request render-target/storage
usage subject to actual device format features. Clear wire floats are
converted only when exact integral values in component range; reject
fractional, nonfinite or out-of-range values. Do not claim full D3D12
integer conversion rules or integer pixel-shader support.
The existing 0x00300000 no-metadata modifier is normalized only on
registry-backed native planes, with original guest flags preserved.
Candidate host must be newly built and physically pass the integer
matrix (required R32_UINT exact dimensions and R32_SINT; other formats
may fail capability queries), then matching guest clear/readback and
addressed lifetime controls plus all previous guest controls before
title observation. Original 18/18 evidence remains historical baseline,
not certification of the new binary. No general integer draw claim.

## Opaque float attachment extension
Operator title observation c4d62b8: 18/18 integer formats, 924201 pixels,
all prior guest controls passed. Title advanced to R32_FLOAT format 41,
2560x1440, UNKNOWN, flags 0x00c00001. Exact existing RGBA16 float opaque
attachment modifier is extended to registry-backed float-clear color formats.
No unknown flag combinations, raw metadata mapping or compression semantics
are inferred. Native-owned allocations, actual driver requirements, address
range overlap rejection, RTV creation and exact R32_FLOAT clear/readback are
checked across the new guest matrix. The host source remains unchanged.

## Opaque storage usage and aligned mip-chain reservation
Operator receipt 8d166f0: 20/20 float attachments and 18/18 integer formats
qualified. New title descriptor rejections: R16_FLOAT 160x90 five mips,
layout 258 requested alignment 4096; and R32G32_FLOAT 2560x1440 flags
0x00c00005. The exact existing opaque color modifier now preserves either
RT or RT+UAV low flags on registry-backed float-clear formats. Driver
capability validation remains mandatory; no metadata interpretation or
new shader execution claim. A bounded small mip-chain reservation on
layouts 257/258 accepts explicit 4096 alignment with canonical 256-byte
XG subresource geometry and a rounded guest reservation extent (<=64KiB).
No subresource offsets are changed. This is a conservative outer-alignment
candidate, not independently verified console packing semantics. Guest
qualification checks 40 format/usage combinations, exact RG32 allocation,
R32 clear/readback for both usages, and all five aligned R16 mips with tail
padding preserved. Prior tests retained. Host source unchanged.

## P0 shared resource semantics (native typed 2D)
Operator receipt 175d610: aligned R16 mip chain and 39/40 float usage cases
passed; title advanced to R32G32_UINT format 17 with 0x00c00005. The new
portable native-resource-policy uses a single typed registry and separate
format class, shape, profile and usage fields, shared by query, creation,
addressed ownership and wire normalization. Both known opaque attachment
usages are applied to all 38 RT-capable general formats, including signed
and unsigned integers. Unknown modifiers and unsupported shapes remain
rejected; physical Vulkan support is queried independently. 4224 static
format/flag combinations plus geometry negatives, and 76 guest physical
format/usage attempts including the exact title extent. Legacy routes,
raw console metadata, typeless aliases, depth execution and graphics
shader compatibility are not generalized by this change. No new title
launch until the broader compatibility pass has been qualified.

### P0 authoritative XG reservation contract
Move bounded small-chain alignment from the guest-side wire rewrite and
rounding to TypedLayout itself. Metadata queries and host resource creation
now validate the same requested alignment and reservation extent; projected
mip offsets still refer only to canonical payload. Added cross-format
roundtrip/padding checks and an exact Vulkan transfer control. Historical
hardware receipts for the previous host do not certify the changed host.

### P0 native-owned mip geometry
Separate native UNKNOWN-layout multi-mip images from the XG backing contract.
RPCs 98/99 use actual Vulkan requirements and support committed/placed
images, full selected subresource copy/upload/readback, and SRV/UAV view
registration. XG projection is not available on native-only images. Existing
XG and single-mip paths retain their original semantics. The new hardware
fixture adds a 12-subresource native copy chain; software Vulkan control
covers four format/usage classes, placed and committed allocation, 48
subresources, overlap rejection, alignment rejection, release/reuse and
padding preservation. Shader execution through these mip views is still
explicitly gated; RTV/DSV mip attachments and arbitrary partial 2D copies
are not implemented by this pass.

### P0 shared allocation extent and aggregate arithmetic
Native requirements RPC and extent checks are shared by allocation-info,
placed creation and addressed color creation. Allocation-info and INFO2
use the same overflow-safe reservation accumulator. Invalid sizes and
alignment cannot mutate the accumulator; final sentinel-sized results are
rejected. Existing committed resource creation still validates actual Vulkan
requirements in the host, without a redundant query. Native mip fixture is
candidate-only to preserve use of earlier pinned hosts. No new laptop run.

## P1 numeric graphics attachment linkage
Separate shader structural validation from target numeric class validation.
Cached and newly compiled variants now validate float/normalized, UINT or
SINT outputs against their actual attachment before creating driver objects.
Integer blend is rejected, not silently disabled. Added synthetic wire
controls for signed and unsigned 32-bit one/two-component render targets,
4 real draws, 256 pixels and 12 invalid variant attempts. This is native
pipeline/recording support for the existing descriptor-free triangle draw
contract, not proof of retail shader translation, arbitrary PSO state,
vertex input, MRT, depth or general descriptor-table execution.
