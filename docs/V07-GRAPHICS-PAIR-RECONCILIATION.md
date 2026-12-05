# V07 graphics pair reconciliation

Offline review of the private graphics argument and launch audit receipts
(2026-12-05). No proprietary modules or raw metadata are included here.

- 21 blocked graphics pairs: all 21 agree in their complete candidate
  FSSM user-data row sequences across VS and PS.
- Six distinct full-layout profiles; nine pairs consume two physical
  resource records, eight consume three, and four consume four.
- Against the captured logical root declaring one SRV and one CBV,
  four pairs match every consumed resource register exactly; 17 do not.
- The 31 optimized SPIR-V modules validated, but all still directly
  load all 32 user SGPR words and the heap base pair. The optimized
  access inventory is not proof of the semantic read mask.
- Identical stage metadata does not establish a mapping for registers
  absent from the root, nor actual raw descriptor/SGPR source semantics.

The pair materializer requires equality of full user-data rows, independently
decoded used-resource rows, no conflicting physical slots, and exact
logical root resolution in both stages. Volatile slots still require
execution-time synchronization. It does not activate retail draw admission.

## Prepared native execution

The host-internal prepared execution path now combines exact-pair argument
preparation, actual retained descriptor snapshots, native heap layout, immutable
PSO state and the existing ordered native draw recorder. A bounded per-device
variant cache matches full translated module bytes, normalized state and live
descriptor layout capacities. Pending submissions independently retain their
pipeline even after cache eviction. Synthetic controls exercise real Vulkan
readback, cache reuse, changed PSO state and failed-creation rollback.

This path is not a guest draw admission route. The recorded title corpus still
has unresolved original SGPR semantics, sampler index bounds and missing root
sources; no private shader values are invented and no production game draw is
claimed. External XMem coherency and physical title qualification remain open.

The original compiler's `--pc-tail-ubo` declares four separate packed DWORD
members rather than a single vector. The argument inventory handles both
layouts, verifies all member offsets, and exercises the flat form in the
native vertex GPU control. This closes a structural incompatibility with the
pinned translator, without making claims about the semantic SGPR map.

## Real corpus reduction result and next diagnostic

Revision 452934a built locally. The private exact-module receipt reported
31/31 validated, 0 narrowed and 0 removed argument reads. This is not a
successful semantic reduction. The next offline qualification compares
standard optimization, exhaustive inlining and supported scalar/SSA passes
on exactly the same private corpus. It records local register storage,
dynamic access paths and helper-call usage, without exporting any shader
or admitting a candidate for execution. Candidate transformations are
separately validated; neither a narrower mask nor validation proves the
original root or SGPR semantic mapping.

## Native normalization candidate

The private optimizer matrix reported 31/31 narrowed for both -O and
inline/scalar/SSA, with zero expanded masks; inlining alone narrowed 0/31.
The host preparation path now offers explicitly opt-in standard -O under
WORMHOLE_NATIVE_GRAPHICS_ARGUMENT_NORMALIZE=1. The input and exact output
are validated, the reflected resource inventory cannot grow or change,
user output interfaces are preserved, surviving inputs must match, and
argument reads cannot expand. The same transformed modules enter the
prepared argument path. No new guest admission is authorized. The
original per-module reduced masks and physical runtime argument semantics
still require qualification. Optimizer versions are recorded by the private
matrix; this opt-in is not a production toolchain pin.

## Reduced ABI metadata candidate

The complete private optimizer receipt groups the 10 vertex modules into
reads {8,32,33} and the 21 pixel modules into {8,9,11,32,33}; both profiles
agree. The original accepted FSSM resource records locate the single table
at s8, inline parameter 1 at s9 and class-6 sampler heap base at s11.
A metadata-derived candidate now builds the argument plan without a manual
per-shader mapping, requires exact non-conservative translated read masks,
root register/visibility resolution, unique stage table, inline parameter
ordinal, and the exact sampler metadata plus direct-index root flag. It
maps tail 32/33 to the native arena base. `--graphics-argument-preflight
PACKAGE -` enables this structural candidate, and checks lowered modules
with spirv-val. Opt-in normalization must be enabled for the reduced
profiles. This is not a GPU execution admission decision: address masks,
index bounds, sampler semantics and live bound root/heap state must still
be established. The 17 previously unmatched root signatures remain open.

## Physical table capture versus declared root

The shared root of the 21-pair corpus declares two records, while some
FSSM layouts consume three or four records, including a CBV at physical
slot 3 that names a register declared at logical slot 1. Treating the two
coordinate spaces as interchangeable is not justified. A separate raw
observation plan derives offsets directly from corroborated original
FSSM records, requires a unique volatile root table at parameter 0, and
validates all raw records against actual retained resources and registered
buffer extents. Private RPCs 120/121 use the distinct physical coordinate
space, enabled only by WORMHOLE_NATIVE_GRAPHICS_RAW_OBSERVE=1 in addition
to the existing recording gates. The guest helper uses the recorded
list heap and handle; it does not accept an arbitrary caller table base.
The resulting native table deliberately has no logical root origin and
cannot enter the existing argument snapshot/draw path. This is a safe
relocation candidate, not evidence of live descriptor population; the
actual title execution path still must invoke the capture and establish
pointer/index semantics. Existing strict logical RPCs are unchanged.

## Ordered first-draw observation

An explicitly opt-in raw observation PSO is now returned only after the
host accepts the exact original pair's physical capture plan. It retains
shader bytes under a process-wide 32 MiB budget and has no executable host
pipeline ID. The input recorder retains bound heaps and handles, constants
and resources; the ordered executor flushes preceding commands before
capturing the exact raw table and sampler heap. Both observations are
retired, their result codes logged without raw pointers or shader values,
and the process deliberately stops before the unqualified draw. Ordinary
PSOs and executable draw serialization are unchanged; diagnostic objects
with no pipeline ID cannot be serialized as executable draws. This mode
requires the existing recording gates plus RAW_OBSERVE=1. It is a bounded
first-use diagnostic, not game rendering or production PSO admission.

## Physical first-use qualification runner

The general engine observer now has `--raw-first-draw`, which requires
explicit initialization authorization, private capture and a fresh matching
host/guest candidate. It additionally runs the prepared heap draw, indexed
input, attachment and pipeline cache controls on the physical RTX 4050.
The observer forwards the raw gate explicitly and produces a sanitized
`raw-first-draw.json` with exact binary/log identities, resource and sampler
HRESULTs, counts, physical adapter and validation status. Duplicate or
inconsistent markers cannot pass capture qualification. The expected stop
is not a successful executable draw, and the launcher retains its original
nonzero title exit rather than converting it to gameplay success.

## Physical qualification and feature-mask retry

The a991e09 physical prepared graphics, integer/depth/opaque attachment,
mip and microtile controls all passed on RTX 4050. The title terminated
before device creation: first RPC feature mask 18 omitted input assembly.
The observer now explicitly enables graphics and input assembly in the
actual supervisor environment, together with absolute private capture
paths. A regression executes the generated environment wrapper against
the old configuration and confirms the required flags (mask 50 when
compute is enabled). The resume utility accepts a fresh sibling retry
output only for the observed raw-first-draw feature-mask failure, verifies
the exact previous integration receipt and binary/log hashes, repeats
admission checks, and retains all old evidence without rebuilding. This
fix does not admit production execution or assert a successful title draw.

## Evidence budget is not pipeline eligibility

The first corrected title launch selected the physical RTX 4050, created
122 diagnostic PSOs and captured 73 unique host requests. Slot 86 reported
128 successes and 5931 failures among recorded calls. Source inspection
found that the guest's 128-request raster file-capture limit also disabled
its raw observation route once exhausted. The raw route now uses an
explicit observation flag and eligible root classification, independent of
file capture success; the host exact physical plan and draw-stop gate are
unchanged. A 16,384-request regression checks independence from the
128-file limit and rejects ordinary and ineligible roots. Raw plan and
retained-pair budget failures are explicitly logged. The ordinary host
path now also identifies exact package misses with no JIT configured.
The title still requires an execution test; no claim is made that every
recorded rejection shares this cause or that diagnostic PSOs render.

The raw observation storage now interns exact immutable VS/PS bytes under
the existing 32 MiB process-wide budget. Stage split and full byte equality
are part of identity; hashes are only lookup accelerators. Every PSO still
requires its own host root/pair plan check and retains its own root and
raster state. References are retired under a dedicated lock. The portable
control exercises 6,001 shared references, changed bytes, distinct stage
splits, budget rejection and complete retirement. No executable pipeline
or root state is shared by this pool.
