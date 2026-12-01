# Native Vulkan V00–V06 evidence audit — 2026-12-01

Branch: experimental/native-vulkan. Reviewed CI checkpoint a5c0b58b1e88e46954593b1a83e2be60b0126b78. This is a progress/exit audit, not a declaration of full title compatibility. No roadmap change. Prior accepted receipts are retained.

| Milestone | Established evidence | Still open |
|---|---|---|
| V00 | Pinned TuxBox ABI and Leonida compiler/runtime source audit; public archive manifest reviewed; independent Rust native backend and explicit PE boundary | Exact private provider/launcher reconciliation, full reused-source dependency and license inventory |
| V01 | RTX 4050 receipt 14618833: three independent 768-byte readbacks, zero validation errors; hosted foundation | No baseline rerun unless concrete regression |
| V02 A–F | Hardware pool (four buffers, one allocation), strict host/local placement and budget rejection, physical device addresses, corrected lifetime recycling, device-only staging, reviewed two-placed-resource heap subset | Actual production COM heap/placement, XMem page holds, guest VA, sparse/residency and multi-queue lifetimes |
| V03 A–E | Pinned direct translation, binary-origin wave32/64, full/tail user-data ABI, image/sampler key tables; matched physical GPU results | General title containers and binding/SGPR packing, arbitrary shader coverage |
| V04 | Recorded commands, descriptor copy, split barriers, grouped submissions, actual hardware mixed replay; 23 commands / 1024 checked bytes / 13 negative controls | Production inline Xbox packet semantics, arbitrary state and async queue ownership |
| V05 | 15 bounded implemented capability groups; A–D3 six hardware-qualified; D4–E5 eight software-executed; E6 mesh translated/lowered but software driver execution blocked | Nine hardware gates D4–E6; general rendering and shader interfaces |
| V06 A–F | Hosted native provider/session/buffer ABI, Wine PE transport, Xbox copy COM interface, batched GPU transfers; both runs at 61e9f33 passed | Hardware qualification and production runtime integration |
| V06 G–H | Native persistent RGBA8 images, RTV heaps, direct lists, clear and pitched copy through actual Xbox slots; foundation run 46659570780 passed both jobs | Hardware receipt, other image/descriptor profiles |
| V06 I | Persistent pipeline objects, trusted exact root+shader identity lookup, Xbox root/PSO/draw slots; compiler run 46661354006 passed two draws, 64 pixels, unknown shader rejection, exactly one native pipeline creation | Strict hardware; general shader/root/descriptor ABI |
| V06 J | Device-local DEFAULT buffer heap and placed view creation through Xbox slots 28/29; copy resolution at physical offsets; deferred heap destruction | Foundation 46665165466 and compiler 46665165425 passed; physical qualification and general placement remain open |
| V06 K | DEFAULT committed buffers and Xbox allocation query, 196608-byte aggregate query, actual 64-byte readback; foundation 46665420946 and compiler 46665420852 passed | Physical qualification, general resource descriptions and UAV |
| V06 L | PE XMem export lookup, contiguous/scattered backing holds and exact run projection; independent fake-export Wine fixture | Foundation 46665784102 and compiler 46665784120 passed; actual XMem remains unqualified |
| V06 M | File-backed PE/Linux bulk arena, 1 MiB patterned GPU roundtrip | Foundation 46666334245 and compiler 46666334240 passed; not zero-copy GPU import |
| V06 N/O | Registered VA, explicit read-only scattered XMem staging, invalidation and retirement | Foundation 46666690805 and compiler 46666690853 passed; synthetic XMem exports only, real writable backing unsupported |
| V06 P | Strict DXBC/FSPX directory validation, exact full synthetic container PSO identity | Foundation 46667046294 and compiler 46667046257 passed; general shader metadata not implemented |
| V06 Q | Persistent translated compute root UAV, bounded VA to BDA and native UBO descriptor | Compiler 46670086491 passed two dispatches, 128 words, one pipeline and VA rejection; strict hardware and general descriptors remain open |
| V06 R | Actual async copy ticket and timeline-backed Xbox fence poll/wait | Foundation 46667470910 and compiler 46667471111 passed; one in-flight copy, not general async queues |
| V06 S | Native X11 WSI swapchain, Xbox PresentX single plane | Foundation 46679465144 Wine job passed VVL 1.4.309 negative control and two frames, zero validation errors; hardware and full WSI remain open |
| V06 T | Isolated explicit native release package/launcher and hash mutation test | Foundation 46673521599 passed release bundle, launch and corruption rejection; private title launcher not integrated |
| V07–V08 | Not entered | Actual initialization, gameplay and matched performance evidence |

## Latest V06I hosted receipt

Compiler workflow 46661354006 at e7d800a1 passed. Actual logs report `V06I XBOX PSO PASS draws=2 pixels=64 unknown_shader_rejected=1`, `V06I PIPELINE_CREATE id=1 live=1` (exactly one), and `V06E HOST PASS requests=12`. Device type CPU (Lavapipe), not RTX 4050. Synchronization validation enabled; the runner rejected any validation error. Foundation 46661354119 passed both jobs.

## V06J/K hosted receipts

Foundation 46665165466: native and Wine jobs passed, log confirms one 131072-byte allocation, two views, three GPU copies in one submission, deferred destruction and stale-handle rejection. Foundation 46665420946: committed-buffer and allocation-query guest markers passed. Both compiler regressions passed. Physical GPU qualification pending.

## Receipt index

- [V00 source audit](NATIVE-VULKAN-V00-LEONIDA-AUDIT.md)
- [V01 hardware](NATIVE-VULKAN-V01-HARDWARE-RECEIPT.md)
- [V02A pool](NATIVE-VULKAN-V02-RECEIPT.md), [B placement](NATIVE-VULKAN-V02B-RECEIPT.md), [C addresses](NATIVE-VULKAN-V02C-RECEIPT.md), [D recycling](NATIVE-VULKAN-V02D-RECEIPT.md), [E corrected recycling/staging](NATIVE-VULKAN-V02E-RECEIPT.md), [F heaps](NATIVE-VULKAN-V02F-RECEIPT.md).
- [V03A compiler](NATIVE-VULKAN-V03A-RECEIPT.md), [B execution](NATIVE-VULKAN-V03B-RECEIPT.md), [C image](NATIVE-VULKAN-V03C-RECEIPT.md), [combined V03D/E, V04, V05A hardware](NATIVE-VULKAN-V03-V05-HARDWARE.md).
- [V05 hardware queue](NATIVE-VULKAN-V05-HARDWARE-QUEUE.md), [B](NATIVE-VULKAN-V05B-RECEIPT.md), [C](NATIVE-VULKAN-V05C-RECEIPT.md), [D1](NATIVE-VULKAN-V05D1-RECEIPT.md), [D2](NATIVE-VULKAN-V05D2-RECEIPT.md), [D3](NATIVE-VULKAN-V05D3-RECEIPT.md).
- [V06A](NATIVE-VULKAN-V06A-PROVIDER.md), [B](NATIVE-VULKAN-V06B-SESSION.md), [C](NATIVE-VULKAN-V06C-BUFFERS.md), [D](NATIVE-VULKAN-V06D-XBOX-ABI.md), [E](NATIVE-VULKAN-V06E-TRANSPORT.md), [F](NATIVE-VULKAN-V06F-INTEGRATION.md), [G](NATIVE-VULKAN-V06G-IMAGES.md), [H](NATIVE-VULKAN-V06H-RTV.md), [I](NATIVE-VULKAN-V06I-PSO.md), [J](NATIVE-VULKAN-V06J-HEAPS.md), [K](NATIVE-VULKAN-V06K-COMMITTED.md), [L](NATIVE-VULKAN-V06L-XMEM.md), [M](NATIVE-VULKAN-V06M-ARENA.md), [N/O](NATIVE-VULKAN-V06NO-XMEM-SOURCE.md), [P](NATIVE-VULKAN-V06P-CONTAINERS.md), [Q](NATIVE-VULKAN-V06Q-COMPUTE.md), [R](NATIVE-VULKAN-V06R-ASYNC.md), [S](NATIVE-VULKAN-V06S-PRESENT.md), [T](NATIVE-VULKAN-V06T-LAUNCHER.md).

## Qualification queue

Reuse accepted evidence. Run V05 nine pending hardware gates using the existing script. V06 base runtime qualification covers A–H and J–K and the separate strict PSO script covers I, using the strict V05E1 compiler output (never the software profile). Commands, from a clean pinned checkout:

```sh
bash tools/native-vulkan/qualify_v05_graphics.sh PINNED_LEONIDA_GIT_REPO PREVIOUS_QUALIFIED_SHADER_DIR
bash tools/native-vulkan/qualify_v06_runtime.sh FULL_COMMIT NEW_OUTPUT_DIRECTORY
bash tools/native-vulkan/qualify_v06_pso.sh FULL_COMMIT STRICT_V05E1_COMPILER_RECEIPT_DIR NEW_OUTPUT_DIRECTORY
bash tools/native-vulkan/qualify_v06_remaining.sh FULL_COMMIT STRICT_BINARY_COMPUTE_RECEIPT_DIR NEW_OUTPUT_DIRECTORY
```

These scripts preserve failure receipts and remove only their own build/prefix on success. Never run on private title inputs. No package installation.

## V06 remaining production exit work, in dependency order

1. Reconcile exact private launcher and provider ABI inventory with pinned sources. Keep backend selection opt-in and separate; no reference provider overwrite.
2. Extend the V06J/K bounded actual Xbox heap/placed/committed path to general heap types and placement. Extend V06M shared staging and V06N/O read-only registered source path to actual writable XMem backing, alias visibility, precise invalidation and shader VA consumers. A separate Linux process cannot import Wine process pointers directly.
3. Derive and implement the real title shader-container / root-signature and PSO identity contract; route general validated RDNA2 code to SPIR-V, including shader-visible descriptors and stage-dependent root data. The V06I registry is a deliberately bounded prepared-fixture path, not arbitrary title shader support.
4. Connect remaining command slots, inline packet recording, state transitions and real asynchronous fence/queue semantics; V06R covers one in-flight async copy, not general asynchronous graphics, compute, future fence events or multi-queue lifetimes.
5. Extend V06S fixed X11 single-plane presentation and V06T isolated synthetic launcher to the actual title window, frame pacing, resize, input, and private launcher/provider selection. Require truthful feature negotiation and fail visibly on unimplemented slots. No silent D3D12 fallback.
6. Verify hardware gates and an integrated non-title launcher/provider smoke before declaring V06 closure. V07 only after a genuine runnable path and explicit private inputs.

No retail title execution, VRAM savings or FPS improvement is asserted. Preserve the existing D3D12/Proton reference backend. Do not equate synthetic completion with production integration.

## Follow-up production metadata

V06S run 46673521599 stopped before presentation: the signed archive offered
three 1.4.309 release candidates. Pin exact rc3 package, observed signing
fingerprint and package identity. No WSI success claim.
V06T independently passed the bundle, launch and mutated-DLL rejection.
RTS0 1.0/1.1 now has an independent checked structural decoder, including
root/range flags, descriptor table offsets, root addresses, constants and
raw static sampler words. DXBC validation invokes it and rejects duplicate
RTS0 parts. Table span planning distinguishes unbounded ranges and APPEND;
it does not allocate descriptors or infer stage user-data packing.
Format reviewed against pinned TuxBox runtime/dxbc/src/rootsig.rs and its
linked serialized DXC/LLVM documentation. No upstream implementation copied.
General runtime translation and descriptor execution remain open.

## Native compute extraction and compilation

The checked DXBC/FSPX decoder returns borrowed native code and raw configuration.
PSV0 supplies compute stage, nonzero bounded workgroup dimensions and wave bounds.
A local extractor feeds the existing pinned raw RDNA2 compiler, with explicit
reviewed wave and USER_SGPR metadata. Source identity, extracted code identity,
compiler profile and module hash are recorded; strict and software integer
profiles are distinct. The Wine compute gate now builds a synthetic FSPX/PSV0
container around independently assembled code, compiles through that container,
rejects a conflicting wave, and executes the resulting exact guest PSO identity.
No title-derived data, automatic FSSM/XDAT decode or general runtime descriptor
binding is claimed. CI pending.

## Ordered XMem copy writeback (V06 follow-up)

Explicit WORMHOLE_NATIVE_XMEM_WRITEBACK=1 supports the bounded slot-44
COPY_DEST buffer profile. Preflight projected committed writable runs, execute
copy on Vulkan, read back and publish exact bytes to the held guest backing.
When any destination uses this path, replay copies in order; an alias source
imports only after the earlier write is published. Preserve the existing
batched read-only source and async copy paths otherwise. Fake XMem mode 7
permits concurrent independent holds for two views of the same scattered
pages. The new Wine gate compares alias readback and guest CPU bytes, checks
both guard bytes, and verifies all three holds released. Externally synchronized
CPU/remap access required; concurrent invalidation is fatal, not atomic rollback.
Not shader-writable, zero-copy, general aliasing, or actual XMem qualification.

## FSSM/XDAT decoder adapter

Use the pinned Apache-2.0 TuxBox DXBC library as an isolated local decoder,
not a second runtime or HLSL compiler. Build its exact source tree with a
separate Rust 1.95.0 toolchain, locked minimal dependencies and retained
LICENSE. Validate DXBC, native DXIL, FSSM descriptor/preamble extents and
compute metadata; export all variants, separately preserving executable
ISA and PC-relative data. No automatic variant selection, no translation
of PC-relative data yet. CI independently constructs synthetic XBCH zlib
records, branch and data separation, two variants and four invalid inputs.
No title data, actual title execution or general shader binding claim.

## Indexed compute library and command batching

Generalize exact local compute package lookup to legacy plus 1024 bounded
library entries (64 MiB total), keyed hash with full byte equality and
collision-safe duplicate rejection. Reuse trusted prevalidated packages;
no on-demand arbitrary ABI or shader execution claim. Each recorded compute
dispatch retains its pipeline and output buffer. One native submission
contains up to 64 recorded dispatches, including rebinds and multiple lists.
Separate aligned dynamic UBO slices prevent root address overwrite before
execution. Synchronize shader memory between dispatches. Native single-call
ABI remains compatible. New CI path builds independently assembled second
shader as synthetic XDAT/XBCH/FSSM, validates extracted code and translates
via pinned Leonida. FSPX and XDAT compute pipelines produce different exact
64-word patterns in one native submission; reject digest mutation, retain
pipeline lifetime after external release. CI pending. Both still use the
bounded wave64 one-root-UAV profile, not arbitrary descriptor layouts.

## Live compute PSO reuse

Exact immutable package identity (keyed hash bucket and full-byte-match ordinal)
now selects a shared live Vulkan pipeline. Distinct monotonically allocated guest
handles have independent lifetime and stale-handle rejection. Bound to eight
unique live pipelines and 128 live handles; final release drops native objects.
No cross-session or inactive-pipeline retention. The Wine compute fixtures now
create duplicate COM PSOs, release the original and execute via the second.
Hosted and strict hardware scripts require one reuse marker and unchanged unique
pipeline creation counts. CI and hardware receipts pending.

## Ordered mixed compute and transfer command lists

Compute queues now accept bounded non-XMem buffer copies alongside dispatches.
Retain command recording order across lists and group adjacent operations of
the same kind. The existing synchronous timeline submissions establish GPU
visibility between compute and copy groups; this is not yet a unified native
command buffer or a general resource state/barrier implementation. CI adds a
write/copy/overwrite/copy gate using two independently translated shader
containers and the same output address, requiring both exact 64-word snapshots.
Direct graphics/compute mixing, XMem and hardware acceptance remain open.

## Fail-fast slot diagnostics

Unimplemented PE COM vtable entries now report the interface class and exact
slot before terminating, rather than a generic fatal message. No unsupported
call is treated as successful. The mixed-command CI marker is emitted on
stdout to match the existing runner contract. Hosted build pending; private
launch and physical hardware are not authorized by this change.

## Runtime capacity (opt-in)

WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB=64..8192 replaces the smoke-only aggregate
limits with an explicit resource allocation budget, up to 1 GiB per buffer,
physical allocation-count headroom and per-heap accounting against 75% of
advertised heap capacity. The budget covers persistent Store allocations,
not all driver, pipeline, transient or other-process memory. This is a static
capacity guard, not live VK_EXT_memory_budget or a residency manager.
The PE provider accepts larger buffer/heap descriptions and chunks mapped
transfers into the existing 16 MiB wire frames. XMem remains bounded separately.
Runtime transport removes the 4096-request ceiling and idle read deadline;
partial frames retain the 30-second limit. Smoke defaults are unchanged.
The hosted gate creates two 20 MiB buffers, rejects aggregate budget overflow,
copies data beyond the previous 16 MiB boundary, releases and reallocates,
and crosses 4096 authenticated requests. Physical qualification, full PE
large-map acceptance, suballocation and multi-device/global accounting remain
open. No retail title data or execution claimed.

The Wine gate additionally creates two 20 MiB guest buffers, fills the full
upload mapping, copies via Vulkan and checks every byte of the readback,
requiring the two chunk sizes in the native log. Vulkan allocation exhaustion
maps to the existing resource-limit status rather than fatal transport loss.
The default smoke allocation-query cap is retained. CI pending.

## Unified guest direct/compute command ordering

The persistent Xbox direct-list path now records buffer copies, compute
and image operations in one ordered stream, preserving independent graphics
and compute root bindings while SetPipelineState selects the active PSO.
Equivalent root objects are accepted by exact serialized identity. The
same ordered replay engine handles compute and direct queues; preflight
checks image state transitions and mapped resources across lists before RPC.
Adjacent operations batch into the existing native Vulkan timeline path.
CI exercises a direct list with two translated compute dispatches, two copies,
RTV clear, transition and image readback. This is general ordering for the
currently implemented operations, not general graphics/descriptor coverage
or a single native Vulkan submission. No new standalone runtime introduced.

## Heap-backed shader addresses

The existing native compute address resolver now receives placed DEFAULT UAV
resources through the Xbox ABI, not only committed buffers. Allocation-info,
committed and placed creation share the same validated buffer-shape contract.
Guest VA ranges remain monotonic, non-reused and lifetime-bound. The direct
queue CI case uses a placed UAV at nonzero heap offset, closes the heap while
the view remains live, rejects the retired sibling address and verifies GPU
writes through the surviving view. Other descriptor kinds, arbitrary shader
access and real XMem shader backing remain outstanding.

## On-demand FSPX translation in the persistent compute runtime

An exact library miss can now opt into local compilation through the pinned
Leonida toolchain, configured by absolute WORMHOLE_NATIVE_COMPUTE_JIT_SCRIPT
and WORMHOLE_NATIVE_COMPUTE_JIT_SOURCE paths. The actual Xbox PSO call passes
the checked FSPX code to the compiler, validates its module and ABI metadata,
and caches the resulting exact guest identity within the existing bounded
library. A second handle reuses the live pipeline; after final release a new
pipeline uses the cached module without recompiling. Software mode is derived
from the selected CPU device and explicit software selector. No network or
persistent game-data export is added. Only the synchronous PSO creation call
has an extended transport reply deadline.

This path explicitly accepts trusted local shader inputs only: physical GPU
addresses are not a security sandbox. Currently supported configuration is
single root UAV, wave64, 64x1x1, two SGPR address words, no set-0 descriptors,
no native config interpretation. FSPX with config, XDAT JIT, other layouts,
stages, workgroups, resource types and persistent disk caching remain open.
The CI gate uses a new binary-origin shader producing 57, with no prepared
packages present, checks 128 words, unknown container rejection, one compile,
two native pipeline creations and one live reuse. Hosted and hardware
acceptance pending; no claim of general title shader compatibility.

## ACCC container and dispatch state reconciliation

The parser now recognizes actual ACCC/FSPX DXBC parts as well as the older
fixture spelling, rejects ambiguous native parts and checks the packed
thread dimensions and wave selector against PSV0 when configuration exists.
ACCC requires a kind-0 record. The runtime compiler accepts the narrow
existing address ABI when the state specifies it, including unconstrained
PSV0 wave bounds resolved by the state. Full container bytes remain the
identity; no metadata normalization or approximate cache hit. Reviewed
references: TuxBox 6e2c5dab runtime/d3d12/src/device/shader_cache.rs and
Leonida https://git.tuxy.dev/tuxy/Leonida/src/branch/main/docs/fspx.md
(kind-0 mapping; upstream current documentation, not the pinned compiler
revision), and LLVM AMDGPUUsage GFX10 COMPUTE_PGM_RSRC1/2 tables.
The current JIT gate uses independent ACCC bytes with configuration instead
of the legacy tag. Other state profiles, FSPX hash prologue/padding handling,
resource tables, slot 67 and production title shaders remain unresolved.

## Runtime XDAT/FSSM compilation

The existing compute PSO miss path now also accepts XDAT with explicit
wave64/64x1x1 PSV0 metadata. The locally pinned decoder is checked against
its build receipt; single layout-6 compute variant, zero LDS and no trailing
ISA data are required before translating. The single-UAV two-SGPR profile
remains an explicit limitation, not an inferred general FSSM binding ABI.
CI uses an independent XDAT container without prepared packages. Ambiguous
variants or missing wave metadata are rejected rather than guessed.

## Private persistent shader module cache

WORMHOLE_NATIVE_SHADER_CACHE optionally points to an absolute, private,
user-owned directory. A content address includes the extracted ISA, pinned
compiler tree, software/strict mode, Python and validator version, and
bridge/tool fingerprints. Per-entry advisory locks serialize publication;
compile_rdna2 validates existing module hashes, receipts and SPIR-V before
reuse. The cache stores local compiled packages (including disassembly)
and must not be published or shared. The existing validated compiler
atomic publication is retained. CI now runs the same native PE workload in
separate host processes and requires an initial miss and subsequent hit.
This caches shader modules, not driver-native pipeline binaries; eviction,
byte quotas and full production shader coverage remain open. No private
cache contents are included in GitHub CI artifacts.

## Persistent render-target format integration

The existing Xbox texture and PSO path now carries DXGI format through to
native dynamic rendering. RGBA8/BGRA8 linear and sRGB, RGB10A2 and RGBA16F
are mapped explicitly, checked for Vulkan color attachment and transfer
support, and accounted by actual texel width. Readback pitch uses that
width; mismatched pipeline/image formats reject. Runtime dimensions are
bounded by the selected Vulkan device and resource budget rather than the
2048 smoke dimension. Legacy in-process/wire RGBA8 entry points remain.
CI adds BGRA8 and RGBA16F actual translated draws and byte-exact pitched
readback. Presentation still accepts RGBA8 UNORM only; texture upload,
arrays, mips, depth, sampled/storage images and arbitrary PSO state remain
open on the persistent Xbox path. Hosted acceptance pending.

## Unified native mixed command submission

The production persistent direct/compute path now encodes mixed operations in
one ordered RPC (opcode 40). The existing copy, image and compute validators
and recorders are shared with homogeneous submissions. Host preflight checks
all ranges, native PSO identities and shadow image initialization before
writing root data; distinct dynamic UBO slices span the complete batch.
Conservative full memory dependencies separate adjacent operation groups;
existing intra-group barriers remain. The complete sequence records into
one Vulkan command buffer and signals one timeline submission. Mixed CI
requires a single native submission with the existing compute/copy/image
output oracles. Mixed XMem writes, multi-queue ownership and asynchronous
mixed submission remain unresolved; current completion is synchronous.

## Persistent texture transfers

The existing Xbox CopyTextureRegion path supports whole-subresource pitched
buffer-to-image, image-to-image and image-to-buffer transfers, including on
COPY queues. Native images support transfer destination usage and track
initialization across a submission. The host resolves placed buffer offsets
and validates format, pitch and source initialization before recording.
Guest image state checks track both copy source and destination; RTVs require
render-target flags. Compatible optimized-clear hints are accepted without
pretending they initialize memory. The CI path uploads a pitched pattern,
copies it to a second texture, then checks every pixel and untouched padding.
This enables real texture ingress but not sampled descriptors, partial
regions, arrays, mips, depth/compressed formats or placed texture backing.

## Shared persistent device-address arena

An explicit WORMHOLE_NATIVE_GPU_ARENA_MIB=16..4095, smaller than the
configured runtime budget, enables one device-local BDA buffer for DEFAULT
buffer heaps and committed buffers. The existing V02 timeline range
allocator now manages persistent heap suballocations; offset zero is
reserved, actual allocation bytes are charged once, transfers resolve
physical backing offsets and retired slices are reclaimed only after
observed queue completion. Each guest heap retains its view lifetime and
non-reused guest resource identity. The direct-queue compute gate adds a
shared-arena run with two independent heaps and a nonzero placed offset.
This is the foundation for common-base root addressing, not a complete
console VA mirror: guest VA remapping, 32-bit descriptor heap addresses,
CPU/XMem alias coherence, sparse residency and actual root packing remain
open. Arena is opt-in; no allocation fallback that changes its semantics.

## Register-resident compute root argument execution

Opt-in WORMHOLE_NATIVE_INLINE_ROOTS=1 with the shared device arena now
accepts nonspilling, all-visible compute root constants and root CBV/SRV/UAV
addresses in serialized parameter order starting at s4. The checked RTS0
parser returns the compact layout to the PE runtime. A configured FSPX PSO
must declare the matching USER_SGPR count; the JIT and private cache include
that count. Guest address arguments hold resources; dispatch records snapshot
constants and references, and the host resolves every address to the common
arena offset, never the host pointer. The existing native ordered command
engine accepts expanded root records in a single submission, using distinct
push-constant data and dynamic tail slices per dispatch. CI exercises two
root UAVs in independent backing heaps and two constants updated between
dispatches, with interleaved copies and 256 expected words. Explicitly still
unsupported: descriptor tables, samplers, spill memory, driver-prefix reads,
XDAT inline metadata, other workgroups, and nonarena resources. Source basis:
Leonida docs/d3d12_vulkan.md at c1af3f2d, section 3.5 and 8.2, and pinned
TuxBox commands.rs slots 37/39/41/43/45. The legacy fixture profile remains
unchanged when opt-in is absent; the inline compiler is not a GPU sandbox.

## Native compute deserialization

Xbox device slot 67 now accepts the measured 72-byte descriptor (root
plus kind 0/1/6/7 pointer-size pairs), validates the mandatory state and
code, preserves optional sections in the exact reconstructed FSPX identity,
and routes to the same persistent PSO creation path as slot 62. Bare FSPX
uses its explicit dispatch state rather than invented PSV0 metadata. The
existing inline compute gate also runs through slot 67 and checks malformed
pointer-size rejection. References: Leonida docs/fspx.md and
D3D12 command objects section 3.5a at 7fefdb1e. Real hash prologues,
PC-relative data, scratch-query slot 11, and additional state profiles
remain outstanding; no claim that the actual FSR DLL executes.

Compiler run 46703289076 found an undeclared little-endian decoder in the
new layout response path (MinGW -Werror). The existing RPC implementation
now exposes that decoder consistently through the shared header; no shader
or rendering behavior was changed in this correction. Full CI pending.

Inline PSO creation now also passes the checked root layout to the compiler
bridge and reconciles each reflected SGPR read against its root argument
kind. Driver-prefix reads, unavailable reflection, code-base dependencies,
descriptor kinds and mismatched address halves are refused rather than
zero-filled. This check is applied to cache hits too. The external compiler
metadata contract is taken from upstream root_sig_contract.py; actual
classification/compatibility of the pinned compiler is subject to CI.

## Physical hardware receipts (2026-12-01)

User-supplied local qualification output, NVIDIA RTX 4050 Laptop GPU
(10de:28e1), Vulkan validation layer 1.4.363. Baseline 438f6248 passed
11 bounded PE/native gates across three runs: texture ingress/readback,
20 MiB transfers, placed resources, shared arena, unified mixed commands,
strict JIT cold/warm, RGBA8/BGRA8/RGBA16F translated graphics, async copy,
fake XMem source/writeback and two-frame native presentation. The three
local receipt hashes, as reported by the subsequent receipt chain, are:
- 26dd15a2dbd063c4439cbd354e6001a4565774cf56b543e929095b05df5c7f66
- eeddbe23cc4ae446b55b6e851e813253b36b4398974b8f172fe2909bd49333a8
- b27b9d9652b8910ddc0510cd75d4e3e193d97c063cce5da462496e4205eda51a

Intermediate revision 535982a35ab1f835b6f4533f91fc1cdc86e7daca passed
strict physical inline-root fixture through slots 62 and 67, each two
dispatches/four copies/one submission, 256 checked DWORDs, two distinct
UAVs, updated constants, missing binding rejection and slot-67 malformed
pointer-size rejection. No reported validation errors; sampled temperature
peak 35.73 C. Reflection receipt SHA256 bb8661408579b35ca4110482ae0e9de6e7797f7306f92fc245564c48ca04a813;
SPIR-V SHA256 80ea5454a8a42a6d831a40057ec5f619dc6651ba27fcef06b4fedc73c51ae7be.
The compiler emitted user_sgpr_reads for s4/s5 constants and s6:7/s8:9
pointer pairs but omitted uses_code_base. This explains CI 46705026611.
The bridge now checks the explicit flag when present; otherwise it verifies
the listing hash, exact decoded instruction byte coverage, and a conservative
PC-free opcode allowlist. It still rejects unknown root reads and missing or
wrong pointer-pair reflection. This is a restricted compatibility path,
not general shader authorization; CI for the correction is pending.
No title executed and no actual XMem provider acceptance is claimed.

## Descriptor heap metadata and copying (V06)

Opt-in WORMHOLE_NATIVE_DESCRIPTOR_HEAPS=1 extends the existing PE provider
with dynamically allocated typed resource/sampler heap slots, a per-device
slot budget, CPU and opaque shader-visible handles, checked default-buffer
CBV/raw and structured SRV/UAV metadata and a restricted point/linear sampler
profile. Device slots 17/18/19/22/23/24 and list slot 32 follow pinned TuxBox
ABI signatures. Range copies preflight bounds and take independent resource
references before replacement; RTV copies share the actual render-target
path. Command lists retain currently bound heap objects. The new PE gate
creates 4096-slot heaps, copies three buffer views and a sampler, verifies
resource lifetime and requires actual six-pixel rendering through a copied
RTV. It explicitly rejects root-table execution (slots 35/36) rather than
pretending opaque handles are console VAs. The 32-byte handle increment is
provisional. Raw game-written descriptors, native V#/T#/S# encoding,
arena-backed GPU descriptors, shader-table snapshots, static samplers and
bindless set-0 dispatch remain next. CI pending; no title execution claimed.

Compiler run 46709934737 at 82cf8d27 passed the foundation independently
but rejected the legacy reflection opcode check before GPU dispatch.
Canonicalize only the explicit _e32/_e64 decoder mnemonic suffixes, retain
exact byte coverage and all root checks, and report a rejected mnemonic
rather than silently allowing unknown instructions. Add positive and
negative suffix controls. This is a proposed format fix pending actual
decoder evidence; the known physical receipt is not a blanket authorization.

## First native GPU buffer descriptor table profile

WORMHOLE_NATIVE_BUFFER_TABLES=1 (with inline roots, descriptor heaps and the
shared BDA arena) adds one finite single-UAV table parameter in one SGPR.
Root-table slot 35 validates the bound heap and aligned handle. The dispatch
captures one raw UAV descriptor through RPC 44, retaining its backing view
and its private device-local snapshot. The host resolves the checked placed
buffer to its arena offset, encodes a stride-zero V# with byte count and raw
OOB_SELECT 3, uploads 32 bytes including zero padding with vkCmdUpdateBuffer,
and records a distinct arena-relative table pointer in the root snapshot.
The host rejects a table ID as an ordinary root address, refuses stale
backing, and releases snapshot storage through normal placed lifetime logic.
This is a trusted independent untyped shader fixture profile, not general
shader safety or full Xbox descriptor semantics. It uses record-time snapshot
semantics and a separate small upload submission per snapshot; execute-time
visibility, slab allocation and coalesced uploads remain future work.
CI uses an independently assembled shader with scalar V# table load and
MUBUF store; two dispatches update different 256-byte windows via the same
rewritten CPU descriptor and verify 128 DWORDs. Missing table is rejected.
Source basis: Leonida docs/d3d12_vulkan.md at a48b953d (sections 3.3–3.5),
docs/buffer_bounds.md at 865631448, docs/sandbox.md raw stride-zero profile.
No code copied, no proprietary inputs. CI and physical acceptance pending.
Sampler/image tables, multiple ranges/tables, structured/typed descriptors,
raw game-written heap memory, direct indexing and spill remain unsupported.
