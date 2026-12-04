# Exact local title pipeline qualification

The public CI fixtures are regression tests, not evidence that a retail shader
has been translated. This opt-in path preserves the actual root signature,
shader bytecode, input layout and pipeline state passed to the native host.

## Capture

Use the normal authorized local title launch and existing game files. On the
machine holding them, create a private directory outside the checkout:

```sh
install -d -m 700 "$HOME/leonida-lab/private-pipeline-captures"
export WORMHOLE_NATIVE_PIPELINE_CAPTURE_DIR="$HOME/leonida-lab/private-pipeline-captures"
```

For the general-engine title observer, use its explicit `--capture-pipelines`
flag with `--authorize-initialization`; it creates the capture directory in the
writable private title output. For the direct `observe_v07.py` launcher, set
`WH_CAPTURE_TITLE_PIPELINES=1` instead. Neither observer requires an external
writable mount. The environment example above is for direct native-host use.

Ensure the variable reaches the **Linux native-host** environment. The capture
starts only after authenticated session setup and records graphics/compute
pipeline creation packets, not arbitrary memory or assets. Each host creates
a private session directory; identical wire records are stored once. The
SHA-256 covers the capture version, original session mask, opcode and payload.
The capture limit is 4096 unique records or 256 MiB. A disk-write error disables
capture without substituting a shader or changing pipeline status. Host logs
contain the record hash, opcode and observed status, not the original bytes.

**Keep captures, compiled modules, replay logs and local receipts private.**
Do not commit, upload, or distribute proprietary bytecode. The repository
contains only source code for the tooling.

## Replay

Build the candidate host normally and supply the same trusted local shader
library/JIT environment used for the title. Do not configure a fixture compiler.
Replay uses the original session feature mask and wire opcode; it creates and
destroys each pipeline through the production RPC in isolation.

```sh
python3 tools/native-vulkan/replay_title_pipelines.py \
  --capture "$HOME/leonida-lab/private-pipeline-captures/session-PID" \
  --out "$HOME/leonida-lab/pipeline-replay-1" \
  --host crates/wormhole-vulkan/target/release/native-host \
  --shader-dir /absolute/path/to/local/shader-directory
```

Use `--inventory-only` instead of host/shader arguments for a hash-verified
inventory. The receipt deliberately does not claim that a pipeline which
creates successfully has rendered anything. Original shader provenance is
established by retaining the authorized title-run logs locally, not merely by
the presence of a capture file. A successful replay is a pipeline admission
result, not proof of correct translation or gameplay. Failed requests can be
replayed without relaunching the title once their exact data has been retained.

## Offline corpus analysis of original shaders

The corpus analyzer accepts captured requests, existing local WHPSO packages,
or the original shader container files extracted during previous title
observations. It does not need another game run or a physical GPU. Supply the
local pinned Leonida checkout and, for XDAT, the previously built pinned
TuxBox decoder with its build receipt.

```sh
python3 tools/native-vulkan/qualify_title_shader_corpus.py \
  --source /absolute/path/to/local/leonida \
  --xdat-helper /absolute/path/to/native-xdat-inspect \
  --xdat-receipt /absolute/path/to/build-receipt.json \
  --capture /absolute/path/to/private-pipeline-captures/session-PID \
  --out /absolute/path/to/new/private-corpus-analysis \
  --translate
```

Alternatively use repeated `--shader vs=/path/to/original-vs.dxbc` and
`--shader ps=/path/to/original-ps.dxbc`, or `--package /path/to/local.whpso`.
Use `--expect-sha SHA256` to enforce previously recorded title identities.
The tool deduplicates byte-identical stage inputs, validates complete ISA
encoding coverage, and reports decoder/translator failure families. Both wave
sizes are probed only when metadata does not establish one. Optional
`--mcpu gfx1013` and `--mcpu gfx1030` are separate diagnostic probes, not
proof that a target architecture or ABI is correct. Valid SPIR-V is not
equivalent to a verified title shader; no module is admitted automatically.
Temporary copies of original bytes, ISA, listings and modules are removed.

For previously observed title shader identities, the tool can extract exact
matching containers directly from local EXE/DLL files without another game
launch. Supply repeated `--expect-sha` values from prior title receipts and
`--scan-file /path/to/actual-game.exe` or `--scan-pe-dir /path/to/local/game`.
The scanner maps the files read-only, checks complete DXBC lengths and hashes,
and accepts only the requested SHA-256 identities with explicit stage tags.
It does not publish or retain extracted raw bytes in the output report.

## Addressed attachment execution

Earlier title observations recorded addressed single-sample color and 4x MSAA
color/depth resources. These resources have native Vulkan image handles, but
previous draw admission rejected the addressed flag unconditionally. The new
candidate claims an exclusive, live guest address interval before native use,
revalidates it before submission, and prevents later overlapping addressed
allocations until the resource's final release. Nonexecuting legacy reservations
retain their prior behavior. A projected/CPU-backed image, invalid mapping or
alias is not silently treated as a native image. This is native-only ownership,
not an implementation of console image metadata or alias synchronization.

The title log markers ADDRESSED_ATTACHMENT_EXECUTION_OWNED and
ADDRESSED_ATTACHMENT_EXECUTION_REJECT distinguish
ownership admission from actual completed draws and presents. This is a
candidate until exercised by the original title and validated on hardware.

The title observation summary now counts addressed ownership admissions,
rejections and completed input draws separately. The exclusive claim is
cached for the resource lifetime; subsequent use still checks the mapped
interval but avoids scanning all other resource intervals on each draw.

## Typed graphics storage images

Original translated graphics shaders declaring explicit typed storage images
now have a route through the guest UAV table and native Vulkan descriptor
snapshot. The SPIR-V image-format and scalar class must match the actual image
format, storage usage and device capabilities. The existing compute UAV path
is unchanged. Only initialized, native-owned, single-layer/mip/sample 2D
images are admitted; formatless access, projected backing and conflicting
simultaneous descriptor/attachment access are rejected. A partial write does
not falsely initialize a whole image. The original title observer counts
completed storage-image draws separately. Existing synthetic rendering tests
remain regression controls, not evidence that the game used this path.

## Typed sampled-image scalar compatibility

The same native image registry now admits signed/unsigned integer sampled
images when reflection matches the actual Vulkan scalar class. Integer
sampling is conservative: no linear filtering or static border sampler is
permitted anywhere in the draw until shader-specific sampler pairing is
proven. Native format sampling support is queried on the selected device.
The title observer records completed integer-sampled draws separately.

## Runtime-sized shader descriptor arrays

Graphics reflection preserves the element type of OpTypeRuntimeArray and
resolves its capacity from a unique finite original root-signature range.
The existing complete native descriptor snapshot materializes that exact
extent. Vulkan runtimeDescriptorArray support is negotiated and checked.
Compute reflection remains strict. Nested runtime arrays, non-table sources,
unbounded root ranges, and snapshots beyond the existing 128-element wire
budget are rejected. This is a bounded runtime-array path, not complete
unbounded bindless heap or direct-indexed heap support. No shader replacement
or invented descriptor count is used.

The capture replay inventory also decodes the original RTS0 parameter and
range records, including unbounded ranges, APPEND offsets, range flags and
root flags. Its deduplicated root census reports the largest actual finite
range and how many ranges exceed the current snapshot budget. This is the
basis for selecting the next heap-capacity ABI changes without assuming a
descriptor count or using invented title layouts.

## Physical title evidence and pre-RPC capture

The 2026-12-04 physical observation captured 48 exact requests and 47 unique
role/byte identities. Its decoded root census contained three roots, no
unbounded ranges, and a largest finite range of one. Six graphics stream
creations succeeded; more than 19,537 returned E_INVALIDARG. Host capture
alone misses guest-side validation failures. The observer now enables the
existing private guest raster capture as well, and the corpus analyzer
accepts these inputs with --guest-capture. The provider records bounded
validation failure reasons and captures available original root/VS/PS bytes
from rejected streams. These are diagnostic changes, not permission to
execute invalid streams. The actual terminating allocation request has
format 19, flags 0x80300006 (depth/stencil plus UAV low bits and unverified
console modifiers); no depth UAV or console metadata semantics are inferred.

## Original corpus result: decoder and metadata separation

The physical capture produced 44 unique stage containers (42 compute, one
vertex, one pixel). The strict helper rejected all 42 compute containers;
all 12 graphics architecture/wave decoding attempts failed exact coverage.
The analyzer now retains bounded helper stderr and counts rejection reasons.
The optional diagnostic-only helper mode preserves structural checks and
executable/data separation but reports unresolved compute launch metadata
rather than suppressing structurally extracted instructions. The ordinary
helper invocation remains strict. Diagnostic analysis cannot translate or
admit a package, and never reports runtime success. These are source changes,
not confirmation that any of the 42 original shaders can now be executed.

## Exact instruction-gap census

The first physical diagnostic extraction recovered all 44 original stage
containers. Fourteen compute shaders achieved exact byte coverage in both
wave probes, while 30 stages remained incomplete. The corpus analyzer now
aligns each emitted instruction against the original byte sequence, accepting
an attribution only when earliest and latest monotone aligned placements
agree. It groups omitted-word encoding prefixes and original FSSM/PSV launch
metadata, deduplicating repeated wave observations. A matching prefix alone
is not an instruction boundary proof. No instruction substitutions or
runtime admission are added by this census.

## Captured corpus: instruction boundaries and launch metadata

All 30 incomplete programs have unique gap alignments, with 38 distinct omitted-word prefixes. The corpus now reports adjacent mnemonics and tests literal source selectors against the public RDNA2 encoding model. A separate LLVM disassembly must consume the entire proposed extended instruction, reproduce every byte, and agree on the mnemonic before a literal extension is counted as independently confirmed. Direct branch targets are reported without asserting that skipped bytes are unreachable from every entry point. The diagnostic helper also tests whether a dimension record starting 20 bytes before the executable agrees with PSV0, preserving both values and the original strict admission policy. No runtime code, shader substitution, or title-specific whitelist is added.

## Physical metadata result and parser correction

All 42 original compute containers corroborate the dimension triplet at
code-20 against PSV0 (35 groups of 8x8x1, seven of 16x16x1). The extractor now
selects a matching independently validated triplet for each variant, retains
the legacy matching form, rejects absent/conflicting PSV0 in strict compute
mode, and identifies the chosen source. The raw instruction gap probe had a
stale variable name after the previous refactor; this is corrected and the
embedded subprocess now has a CI plumbing regression gate. The earlier 14
exact instruction decodes remain the latest successful decoder evidence.
The host JIT's explicit wave64/64x1x1/LDS0 runtime gate is unchanged; correct
workgroup dimensions alone do not establish native shader execution.

## Strict independent decoder candidate

The corrected strict FSSM helper has been qualified on all 44 captured stage
containers, including 42 corroborated compute workgroup triplets. The prior
instruction probe reports 36 of 38 missing-word gaps immediately following
v_nop_e64. This is not sufficient evidence to classify the missing words as
literal operands or padding. An optional independent LLVM decoder path now
accepts only whole streams with exact original encoding coverage and uniquely
aligned agreement with every accepted pinned-decoder instruction, including
its mnemonic. A complete independently decoded listing can be used for
offline graphics translation only; it is not runtime admission. Separate
metrics preserve the pinned exact-decoding baseline. Gap span validation
and non-sensitive operand-selector summaries expose the actual boundary
failure without altering executable bytes or treating unknown words as NOPs.

## Literal-bearing no-op prefix candidate

The physical strict corpus reported 38 missing words, all at offsets 8 or 20;
36 follow VOP3 V_NOP and all 36 have source selector 255. LLVM rejected all
incomplete streams. Public RDNA2 ISA and independent console instruction
research motivate an entry-prefix recovery path for exact GFX10 VOP3 NOP
encodings with literal selectors. It retains all 12 instruction bytes,
requires exact pinned decoding of the 8-byte base and the unchanged suffix,
and validates direct SOPP branch destinations against original instruction
boundaries. It also examines previously exact streams, since a literal can
coincidentally decode as an instruction. No runtime gate is relaxed. The
receipt distinguishes pinned byte coverage, independent decoder agreement,
and recovered literal prefixes; semantic equivalence requires additional
qualification. No proprietary instruction bytes are published.

## Physical recovery milestone and original compute compilation

The literal-NOP prefix candidate recovered complete byte coverage for all
44 captured shader containers (42 CS, 1 VS, 1 PS), and both graphics stages
validated as SPIR-V under each of two diagnostic wave choices. The raw
pinned-decoder failure count is retained as a baseline, not a count of
corrected-stream failures. The corpus compiler now also accepts corrected
original compute listings and corroborated PSV0/FSSM workgroup dimensions,
passes the actual DXBC to the translator, and independently checks the
emitted entry model and literal LocalSize. It does not fabricate a user
SGPR count or claim that the original LDS mapping is implemented. An
optional private bounded module inventory retains only validated candidate
modules for later ABI review, not WHPSO runtime packages. Explicit wave
selection, user-data mapping, LDS semantics, stage linkage and actual GPU
execution remain separate gates. The runtime backend is unchanged.

## Original compute translation rejection and root-aware bridge

The full captured corpus retains complete recovered byte coverage. All 84
compute translation attempts failed in the translator, before module
validation; the four graphics candidates remain validated offline. The
compiler bridge now retains normalized exact rejection reasons and optional
bounded private full diagnostics. Captured compute RPCs retain exact root
associations and independently parse their original RTS0 layouts. The optional
root-profile compilation path mirrors the already implemented legacy root UAV
and inline root-data ABI, supplying the modeled register count only when all
associated roots admit the same layout. It validates reflected root reads
against that modeled layout. This is an offline candidate, not an assertion
that the root count has been corroborated with FSSM hardware state. Unknown
root forms receive no invented count. Runtime admission remains unchanged.

## Reconcile retained original compute library before recompiling

The December 3 private compute admission receipt records 42 independently
validated normalized modules, 42 observed driver creations and 32 physical
binding maps (package SHA-256 2cfb6bbb1c67edc4bad1b34ba388db5e550f28c8f29d26b8fc3af057f7930701).
Dispatch was not verified. The new captured corpus also contains 42 compute
programs, but counts alone cannot establish identity. The reconciliation tool
requires the previous package hash, exact original root and shader bytes,
manifest identity, independently checked SPIR-V entry/dispatch dimensions and
binding coordinates, and a fresh spirv-val pass. It checks recorded physical
map consistency without inferring physical offsets from logical root ranges.
It also extracts normalized reasons from the already retained compiler logs.
No runtime admission, generated shader, proprietary data publication, or
replacement instruction is authorized. Reuse of prior modules is preferable
to recompilation when exact identity and qualification agree.

## Physical descriptor admission isolation

All 42 exact captured compute identities and their modules and manifest
identities revalidated. The 32 present physical maps fail the independent
root-range membership check; the other 10 have no physical map. The original
host replay with the optional manifest attached created zero pipelines despite
successful hardware session initialization. A failed plan previously aborted
loading the entire library. Manifest identity validation remains global, while
physical plan construction is now transactional per entry. Rejected plans
cannot create descriptor snapshots or dispatch. Creation-only pipeline handles
remain available, as in the original manifest-free title run. The replay tool
can additionally compare the manifest-free baseline, report creation status
codes and host package failures, and census mismatched logical coordinates.
This does not authorize mappings absent from the actual original root or
prove original shader semantics.

## Compact compute physical table verification

The isolated native host restored 42/42 pipeline creations both with and
without the binding manifest, with zero Vulkan validation errors. The 32
recorded maps are rejected because a single compact root is shared by shaders
with different physical resource registers. Earlier translation evidence
corroborated FSSM user-data records, used-resource records and PSV0. The native
host now independently parses bounded XDAT/XBCH/FSSM and PSV0 metadata from
the exact original shader for any mapping outside logical RTS0 ranges. Every
resource must have unique agreement in all three metadata tables, including
physical byte offset, class, register, space and compute table-zero SGPR.
Only typed image and uniform-buffer descriptors are supported. The existing
single-table topology, static sampler, reflected shape, ownership and live
resource constraints remain in place. The independent Python audit implements
the same contract without using the host result. No mapping is inferred from
logical descriptor ranges, no root signature is rewritten, and no fabricated
resources are created. Revalidate actual plans before any dispatch claim.
