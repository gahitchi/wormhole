# Native sparse image tile backing

Hardware report for RTX 4050 (10de:28e1), baseline 4ede715:
sparseBinding, sparseResidencyImage2D/3D, sparseResidencyBuffer, alias and
strict nonresident support were advertised; all six memory controls passed.
The seven tested color formats reported sparse granularity (RGBA8/BGRA8
128x128, R8 256x256, RGBA16F 128x64, BC1 512x256, BC3/BC7 256x256).

The new opt-in WORMHOLE_NATIVE_SPARSE_IMAGES=1 requests 2D sparse
residency on a suitable graphics/compute/sparse queue. The native Store
reserves optimal images without backing, queries the actual memory and
sparse requirements, validates tiles against mip/layer extents, binds and
unbinds independent VkDeviceMemory allocations via the existing timeline,
and includes the allocations in the common pressure/slot/accounting
limits. Explicit synchronous upload/readback of resident ordinary color
tiles preserves bytes, including block-compressed payloads. A newly bound
tile is undefined until uploaded. Unbound/uninitialized readback fails.
Unbinding intentionally discards contents; a caller must save and restore
them before discarding if needed. No automatic eviction is enabled.
Metadata-bearing images and opaque mip tails are not backed by this path.
The private Store API is not yet exposed to retail RPC or descriptors.
No guest alias semantics or 3D sparse binding is claimed.

The hosted unit test checks geometry/edge and tail rejection. The ignored
physical test covers seven formats, budget rollback, bind/unbind/remap,
readback, preservation of a neighboring tile and independent accounting.
Run with the exact RTX 4050 selection and validation enabled. Physical
execution, opaque tail mapping, descriptor coverage and title admission
remain pending. The consolidated MVP rejects the new flag until those
contracts are implemented.

## Opaque mip tails
The driver-reported opaque color tail is validated against the allocation extent,
alignment, stride and single-tail flag. Tail bindings share timeline and pressure
accounting with ordinary tiles; per-layer tails retain independent contents, whereas
single-tail bindings cover all layers. Explicit transfers cover a complete tail mip
and track initialization separately per layer and mip. Unbinding invalidates exactly
the affected initialization records. Metadata aspects are still rejected. No automatic
content preservation or retail descriptor integration is enabled. Unit tests cover
both tail geometries; an ignored physical control covers two layers, rollback,
remapping, readback and accounting on the actual driver.

## Ordinary tile content preservation

Explicit eviction now captures an initialized tile in a bounded host snapshot,
waits for its transfer, then unbinds physical memory. The shared buffer/image
snapshot cap and live RAM reserve apply. Explicit restoration or the next tile
transfer rematerializes the tile and uploads the original bytes before discarding
the snapshot. Invalid requests do not restore backing; a failed recoverable
admission retains the snapshot. Device/retirement failures poison the session.
Snapshot entries count toward the Store slot cap and shared snapshot accounting.
Destroying a sparse image also releases its saved data. Tail eviction still
discards contents and requires explicit reinitialization. No global automatic
pressure eviction or descriptor-driven scheduling is enabled. The physical
regression checks RGBA8 and BC7, snapshot-limit rejection, restore-limit rejection,
transparent read restoration, repeat cycles, neighboring data and cleanup.

## Content-preserving opaque tail groups

Eviction snapshots every initialized subresource of a single opaque binding,
including every array layer for SINGLE_MIPTAIL. It reuses one bounded staging
buffer, validates the combined shared snapshot budget, and unbinds only after
all reads have completed. Restore retains the snapshot until all uploads retire.
Undefined subresources remain undefined; invalid reads do not trigger restore.
Both buffer and image snapshots share accounting. Raw destructive tail unbind
remains a separate operation and cannot overwrite a saved group. The physical
control covers three initialized subresources in two layers, snapshot and restore
budget rollback, byte-exact transfer-driven restoration, and destruction with
saved data. The tile and tail paths remain private; shader residency admission
and automatic pressure selection are separate work. Hosted and physical tests
of the preservation changes are required.

## Automatic pressure-driven ordinary tile residency

Explicitly enrolled initialized ordinary tiles on discrete memory heaps use
LRU selection after existing reclaimers fail physical admission. The Store
reserves one accounted 64 KiB coherent system-memory staging buffer before
enrollment; the pressure path never allocates Vulkan staging or re-enters
allocation admission. Snapshots obey the common RAM reserve and capacity.
Restoration binds first, since binding can evict another tile into that same
scratch buffer; only then does it copy the saved bytes to staging. Raw destructive
unbind of enrolled tiles is rejected. Unenrolled tiles and tail groups are not
pressure candidates; UMA and VRAM-backed scratch are rejected. The last enrolled
image release frees scratch. The private control tests full-budget LRU eviction,
snapshot-limit rejection, two transparent restores, non-enrolled contents and
complete cleanup. No descriptor/shader admission yet; no title use enabled.

## Protected synchronous sparse read sets

The Store validates every requested initialized tile or tail mip before changing
residency, deduplicates the complete set, and protects ordinary requested tiles
from pressure eviction while restoring all operands. The callback executes only
if every operand is available; pins are retained until GPU work drains, including
on callback errors. Destructive unbind, explicit eviction and image destruction
are rejected for protected operands. Failed admission can leave successful
restorations resident but never executes the callback or loses logical data.
A physical regression checks simultaneous residency under pressure, duplicate
requests, insufficient capacity rejection and cleanup. This private synchronous
contract is groundwork for descriptor admission, not yet shader integration.

## Protected sampled image views

A sampled-view range enumerates every ordinary tile and opaque tail subresource
reachable by shader sampling. All requested views share one protected read set,
including overlapping views and array layers. Invalid ranges, unsupported linear
filtering, uninitialized data, and oversized sets are rejected before execution.
Immutable native views are cached (64 per image), and GENERAL-layout shader-read
barriers are recorded before the synchronous callback. Views remain owned until
image destruction or Store teardown. No assumption about dynamic shader access
patterns is made. This is a conservative host-side sampled-view contract, not
retail descriptor transport or sparse shader residency feedback.

Physical regression on a 128x128-granularity discrete GPU:

```sh
glslangValidator -V --target-env vulkan1.1 -S comp crates/wormhole-vulkan/tests/fixtures/sparse_sample.comp -o /tmp/wh-sparse-sample.spv
WORMHOLE_SPARSE_SAMPLE_SPV=/tmp/wh-sparse-sample.spv WORMHOLE_NATIVE_SPARSE_IMAGES=1 WORMHOLE_NATIVE_TEST_MEMORY_ACCOUNTING=1 cargo +1.85.1 test --manifest-path crates/wormhole-vulkan/Cargo.toml --locked --release --lib native_sparse_sampled_view_vulkan -- --ignored --nocapture
```

The fixture samples four tile contents through a real Vulkan compute descriptor,
with an eviction/restore, insufficient-budget rejection, and view deduplication.
The ordinary CI builds and validates the fixture and runs CPU range tests; physical
sampling remains hardware-dependent.

## Retained compute descriptors

The existing immutable compute descriptor table now accepts registered native
sparse SRVs, mixed with dense storage outputs and existing uniform/sampler
bindings. A captured table owns a reference to each registered view; destruction
is rejected until those references retire. Ordered dispatch derives the complete
read set from the immutable snapshot, restores it, and holds all required tiles
through retirement. The async entry point returns a completed ticket for sparse
batches, without passing sparse resources through dense alias/copy-lane analysis.
Dense-only batches retain their existing asynchronous path. Unsupported sparse
UAVs, nonidentity swizzles and uninitialized subresources are rejected.

This path requires native sparse resource creation; guest reserved texture
creation, tile mapping RPC transport, and retail graphics remain separate work.
The physical regression uses actual retained table capture and ordered dispatch,
including async-call synchronous fallback, budget rejection and data readback.

```sh
glslangValidator -V --target-env vulkan1.1 -S comp crates/wormhole-vulkan/tests/fixtures/sparse_descriptor.comp -o /tmp/wh-sparse-descriptor.spv
WORMHOLE_SPARSE_DESCRIPTOR_SPV=/tmp/wh-sparse-descriptor.spv WORMHOLE_NATIVE_SPARSE_IMAGES=1 WORMHOLE_NATIVE_TEST_MEMORY_ACCOUNTING=1 cargo +1.85.1 test --manifest-path crates/wormhole-vulkan/Cargo.toml --locked --release --lib native_sparse_compute_descriptors_vulkan -- --ignored --nocapture
```

## Retained bindless graphics descriptors

The existing physical graphics table and typed heap now resolve registered sparse
SRVs. Planning is independent of residency; execution derives the protected
working set from every retained image key AND explicit typed fallback. The
complete set is restored before descriptor creation/draw, and protected until
retirement. Dense attachment feedback and format/filter checks remain active.
Sparse storage images, render targets, non-bindless graphics and guest reserved
resource transport are not admitted by this change.

The physical regression shares the existing split-ABI raster fixture, verifies
two draws with eviction between them, failed-budget admission, retained table
lifetime and readback. Run using the existing graphics heap control environment
with sparse images enabled and the filter `native_sparse_graphics_descriptors_vulkan`.

## Pooled native sparse image backing

The opt-in `WORMHOLE_NATIVE_SPARSE_IMAGE_POOLS=1` profile suballocates ordinary
image tiles from compatible 16-page device memory slabs, grouped by exact
memory type and driver block size. The full slab is budgeted once; each bound
page owns a distinct aligned offset. Empty slabs are freed immediately after
unbind retirement. Under tight budget, smaller one-page slabs are allowed.
Independent backing remains the default for regression comparison; opaque mip
tails retain their existing dedicated allocations. A 4096 resident pooled-page
limit bounds metadata independently of the 64 dedicated-page ceiling.

The accounting oracle reconstructs every pool's occupancy from the actual
image bindings and rejects overlapping, missing, or invalid offsets. Snapshot
admission accounts for the fact that an eviction from a partially occupied slab
does not release physical VRAM. Pools can span multiple compatible images.

```sh
WORMHOLE_NATIVE_SPARSE_IMAGES=1 WORMHOLE_NATIVE_SPARSE_IMAGE_POOLS=1 WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB=128 WORMHOLE_NATIVE_TEST_MEMORY_ACCOUNTING=1 cargo +1.85.1 test --manifest-path crates/wormhole-vulkan/Cargo.toml --locked --release --lib native_sparse_image_pools_vulkan -- --ignored --nocapture
```

The physical control binds 96 tiles in six slabs, reads independent contents,
restores an evicted tile without growing physical allocation, destroys one of
two sharing images, and verifies complete final cleanup. Queue binding remains
synchronous; guest reserved texture mapping is not yet exposed.

## Transactional multi-image sparse binding batches

The Store accepts a bounded list of raw ordinary-tile and opaque-tail binding
changes, validates geometry, current ownership, duplicate aliases and saved
content restrictions before staging, and groups the native bindings by image.
A single timeline-signaled queue-bind operation applies the complete batch.
New backing is charged while staged; failure before submission releases only
new backing. Old backing is not reused or freed until completion. This is a
conservative admission contract: mixed batches must fit additions before crediting
removals, and unrelated managed pressure eviction can survive a rejected batch.
It works with dedicated or pooled ordinary backing. Content-preserving restoration
still uses the existing transfer path; this raw batch API is not yet a guest RPC.

```sh
WORMHOLE_NATIVE_SPARSE_IMAGES=1 WORMHOLE_NATIVE_SPARSE_IMAGE_POOLS=1 WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB=128 WORMHOLE_NATIVE_TEST_MEMORY_ACCOUNTING=1 cargo +1.85.1 test --manifest-path crates/wormhole-vulkan/Cargo.toml --locked --release --lib native_sparse_binding_batches_vulkan -- --ignored --nocapture
```

The physical control verifies a 16-tile single-ticket bind, duplicate/invalid
range rejection, late allocation failure without issuing the batch, mixed
cross-image ordinary/tail changes, exact readback and final accounting.

## Timeline-retired asynchronous sparse binding batches

The host batch API now has an asynchronous entry point returning the exact
primary timeline ticket. Submissions chain on that timeline rather than draining
before and after each batch, except for pressure reclamation or the bounded
submission window. Logical unbind removes the mapping immediately; a separate
retirement queue holds the original physical backing and its memory charge until
actual completion. Rebinding may use another free slot, never a retiring slot.
Retirement is integrated with existing timeline waits, allocation pressure,
accounting audits and device-idle teardown. The synchronous wrapper still drains.

```sh
WORMHOLE_NATIVE_SPARSE_IMAGES=1 WORMHOLE_NATIVE_SPARSE_IMAGE_POOLS=1 WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB=128 WORMHOLE_NATIVE_TEST_MEMORY_ACCOUNTING=1 cargo +1.85.1 test --manifest-path crates/wormhole-vulkan/Cargo.toml --locked --release --lib native_sparse_async_bindings_vulkan -- --ignored --nocapture
```

The regression chains bind, unbind and rebind tickets, checks no premature slot
reuse, tail retirement, readback and final reclamation. This does not yet make
content-restoring uploads or descriptor consumption fully asynchronous, and
no guest-facing reserved image RPC is added by this change.

## Asynchronous sparse transfer batches

The host-internal transfer path supports up to 4096 ordinary-tile and opaque
mip transfers in a single command submission. Whole-batch validation uses
shadow initialization and layout state; uploads earlier in a batch may be read
later in that batch without marking unrelated tiles initialized. Physical access
tracking covers exact staging ranges, pooled page offsets and complete opaque
tail bindings. Queue timeline dependencies order transfers after pending binds.
Host access must use the existing coherent read/write entry points or wait for
the transfer ticket. Direct staging destruction waits on tracked conflicts;
normal deferred retirement retains backing until completion. Existing synchronous
transfers and content-preserving restoration remain unchanged for comparison.

```sh
WORMHOLE_NATIVE_SPARSE_IMAGES=1 WORMHOLE_NATIVE_SPARSE_IMAGE_POOLS=1 WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB=128 WORMHOLE_NATIVE_TEST_MEMORY_ACCOUNTING=1 cargo +1.85.1 test --manifest-path crates/wormhole-vulkan/Cargo.toml --locked --release --lib native_sparse_transfer_batches_vulkan -- --ignored --nocapture
```

The physical control chains mapping and upload/readback without an intermediate
wait, verifies a disjoint coherent CPU write remains independent, validates
rejection of partially invalid batches, checks byte-exact results and staging
retirement. Snapshot restoration and guest RPC wiring remain separate work.

## Batched content-preserving restoration

The pooled profile now consolidates missing data in a protected descriptor read
set. It deduplicates ordinary tiles and opaque groups, restores every previously
initialized tail subresource, packs up to 16 MiB of private staging, and queues
one binding batch followed by one upload batch. Snapshots remain owned until
upload submission; staging remains charged through its exact timeline ticket.
Read-set preparation falls back to the existing reserved-scratch implementation
on recoverable capacity rejection. A failure after successful bind submission
poisons the session rather than exposing partial restored contents. The existing
sampled-view callbacks remain synchronous; this is not yet a guest RPC.

```sh
WORMHOLE_NATIVE_SPARSE_IMAGES=1 WORMHOLE_NATIVE_SPARSE_IMAGE_POOLS=1 WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB=128 WORMHOLE_NATIVE_TEST_MEMORY_ACCOUNTING=1 cargo +1.85.1 test --manifest-path crates/wormhole-vulkan/Cargo.toml --locked --release --lib native_sparse_restore_batches_vulkan -- --ignored --nocapture
```

## Normalized native sparse image RPC (experimental)

Opcode 125, version 1, is explicitly enabled by both
`WORMHOLE_NATIVE_SPARSE_IMAGES=1` and `WORMHOLE_NATIVE_SPARSE_IMAGE_CONTROL=1`.
Commands: 1 create (five LE u32 width,height,layers,mips,DXGI; returns u64 id),
2 query (u64 id; returns 13 u64 width,height,layers,mips,first tail mip,
granularity width,height,block bytes,logical bytes,tail offset,size,stride,
single-tail flag), 3 mapping (32-byte rows: u64 id, u32 kind,mip,layer,x,y,resident;
kind 0 ordinary, 1 opaque group with mip/x/y zero), 4 transfer (48-byte rows:
u64 image,staging,offset; u32 mip,layer,x,y,upload,reserved zero), 5 destroy
(u64 id). Commands 3/4 return the primary timeline ticket. Existing coherent
staging operations and wait-ticket RPC remain the synchronization contract.

This transports real native allocations and geometry, not D3D12
GetResourceTiling semantics. It deliberately does not implement guest heap
aliasing, explicit tile-pool offsets, or the Xbox reserved-texture COM adapter.
The MVP rejects these experimental flags in both guest and host. CI checks the
disabled control; physical qualification uses:

```sh
python3 tools/native-vulkan/qualify_sparse_image_rpc.py --host crates/wormhole-vulkan/target/release/native-host --device 10de:28e1
```

## Explicit native sparse texture heaps

Opcode 125 commands 6 (u64 compatible image, u64 bytes -> u64 heap), 7 (u64
heap -> empty), and 8 (40-byte rows of u64 image,heap,byte offset; u32
mip,layer,x,y -> u64 ticket) expose image-only explicit physical heap offsets.
Heap 0 with offset 0 unmaps. The whole batch is validated before queue bind;
exclusive ownership, exact memory type/block alignment, range limits and live
heap lifetime are independently audited. An exact unchanged map is a no-op;
replacement discards logical initialization, never invents preserved data.
Private managed eviction is rejected for explicit pages. The explicit mapping
operation currently waits for retirement before publishing changes. It does not
support opaque tail offsets, overlapping aliases, mixed buffer/image heaps,
heap-before-image creation or Xbox COM slot mapping. These distinctions are
required before claiming compatibility with D3D12 UpdateTileMappings.

Physical test:
```sh
WORMHOLE_NATIVE_SPARSE_IMAGES=1 WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB=128 WORMHOLE_NATIVE_TEST_MEMORY_ACCOUNTING=1 cargo +1.85.1 test --manifest-path crates/wormhole-vulkan/Cargo.toml --locked --release --lib native_sparse_explicit_heaps_vulkan -- --ignored --nocapture
```

## Consolidated hardware qualification

Run `bash tools/native-vulkan/sparse-hardware.sh 10de:28e1` from a clean
checkout. It uses a single Cargo target directory, verifies both shader fixtures,
runs the dedicated baseline and pooled physical controls separately, exercises
the explicit-heap RPC, and records the exact commit, GPU and hashed evidence.
The script never launches a title or accesses private game assets. A failed
case stops the run and preserves its logs. Set CARGO_TARGET_DIR to an existing
build location to reuse compiled dependencies; the receipt itself stays in a
fresh directory. Hosted CI validates script syntax and disabled RPC only.

## Explicit opaque tail ranges

Opcode 125 command 9 accepts 48-byte little-endian records: u64 image,heap,byte
offset; u32 kind,mip,layer,x,y,reserved (zero). Kind 0 denotes an ordinary tile;
kind 1 denotes an opaque group and requires mip/x/y zero. Single-tail aliases
are normalized to group 0. A shared interval index rejects overlap between
ordinary and opaque bindings, including pending additions. Full group sizes
come from Vulkan, never inferred from linear texel sizes. Exact no-op retains
initialization; reassignments invalidate initialization. Heap bytes are charged
once and mapped groups count once in the backing inventory. Transfers track the
actual opaque backing offset. Mapping still uses synchronous retirement and
exclusive ownership, not concurrent aliases. The earlier command 8 is unchanged.

The physical RPC control also maps an opaque mip tail and ordinary tile in one
heap, rejects overlapping byte ranges and duplicate single-tail aliases, checks
byte-exact last-mip readback, invalidates initialization on replacement, and
verifies heap destruction after unmapping.
