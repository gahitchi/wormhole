# Native Vulkan milestone closure — V00–V08

Execution order adopted 2026-12-01 at the maintainer's request: complete the
earliest unfinished milestone before extending higher milestones. This does
not change the original roadmap, remove the existing implementation or
invalidate accepted evidence. Existing D3D12 backend remains intact.
Accepted native runtime source baseline: 045f5905027a4ef105ea88e9799b06094c7be545;
foundation 46713105464 and compiler 46713105517 both passed. The multi-table
extension is not included in this checkpoint.

## V00 — architecture and source provenance (accepted, scoped)
- Confirm the exact source identities and licenses of reused components.
- Record the private launcher/provider interface inventory without exporting
  private inputs, and identify the boundary contracts that V02–V06 must meet.
- Reconcile native and reference backend responsibilities and release scope.
- Exit: reviewed dependency/source manifest and interface inventory; any
  unresolved evidence must be explicitly identified rather than guessed.

### Verified source identities and dependency inventory (scoped)

| Component | Pinned identity | Acquisition |
|---|---|---|
| Wormhole native runtime | 045f5905027a4ef105ea88e9799b06094c7be545 | GPL-3.0-only Rust/Ash executor and PE adapter |
| TuxBox | 6e2c5dab406139014ed3f710151de023519c4265; tree 2973743849ba6563dbd3772cbcd8ddc889ada884 | Apache-2.0; vendored XG layout and isolated XDAT decoder |
| XG layout | subtree e25bf603f654a809f1d38c728acf2a8a1b83727c | Vendor UPSTREAM.json, LICENSE, Tombox license |
| TuxBox DXBC decoder | subtree 34f360cbd9a4370bdb27c7a3df3509a0a1ebbe72 | Exact Git archive and locked isolated build |
| Leonida compiler | 05b8a67a96c16eb026177cc0d9278a9fba4d7a39; tree 0f038ae6c6fdb4fd2ef765367a7bd4593e05b997; translator blob 67b697aeca75d300b0c26f508d0e934c0d9d4e78 | Local pinned tools archive and LICENSE |

Verified all eleven XG manifest upstream blob IDs and byte lengths against
the TuxBox commit tree. The eight entries marked unmodified also match the
tracked Wormhole blob IDs; the three modified source files are separately
identified in the vendor manifest. Corrected its repository tree field:
previously it incorrectly repeated the commit SHA. This does not change code.

Native Rust lockfile: ash 0.38.0+1.3.281, libloading 0.8.9, cfg-if 1.0.5,
windows-link 0.2.1, vendored tuxbox-xg-layout 0.1.0. XDAT isolated lockfile:
miniz_oxide 0.8.9, adler2 2.0.1, local native-xdat-inspect and tuxbox-dxbc
0.1.0. Registry packages have pinned checksums. Native build toolchain
1.85.1; XDAT 1.95.0. External tools include Python, LLVM MC, SPIRV-Tools,
Vulkan loader/ICD/validation layers, MinGW and Wine. Host system packages
are not all locked to exact binary versions.

This is an inventory, not a completed license clearance. Verify registry
license texts, full exported Leonida dependency closure and redistribution
notices before public binary distribution. Local launcher identities and both provider export inventories have now been
collected and reconciled with the reviewed source contracts. See
[NATIVE-VULKAN-V00-BOUNDARY.md](NATIVE-VULKAN-V00-BOUNDARY.md).
V00 exit accepted within architecture/inventory scope. Exact production
binary selection and full release compliance remain V06 requirements;
behavioral compatibility remains V02–V06 qualification. No title data or
execution authorized.

## V01 — foundation (accepted)
Existing physical RTX 4050 receipt plus hosted CI. Reopen only on concrete
regression or changed foundation contract.

## V02 — memory engine (active)
- Physical heap and resource allocation with checked requirements, correct
  memory types, suballocation, alignment, and resource lifetime.
- Actual guest virtual address and alias/page mapping contract, backing
  holds, invalidation and ordered CPU/GPU visibility.
- Dynamic budget accounting, pressure behavior, residency and sparse
  requirements supported by reviewed ABI; bounded allocation failure.
- Texture backing/placement and safe retirement at the memory boundary.
- Exit: production memory APIs, host/guest integration and focused physical
  evidence for changed paths. Do not equate synthetic address-space tests
  with real XMem backing acceptance.

## V03 — shader engine
General supported container extraction, stage-specific root packing,
descriptor/bindless access, code data/scratch/LDS and verified translation.
Retain existing strict hardware receipts. Exit: production compiler and
binding contract ready for consumers.

## V04 — command engine
General command recording and packet decoding, resource state tracking,
ordered replay, async queues, fences and retirement. Exit: correct mixed
command execution and lifetime behavior on supported hardware.

## V05 — graphics engine
Integrate general graphics state, resources and views, texture sampling,
vertex/index/indirect drawing, depth/stencil, render targets, MSAA, mesh
where required. Complete outstanding relevant hardware acceptance using
existing receipts. Exit: general production graphics interfaces.

## V06 — runtime integration
Combine the completed subsystems in the real opt-in provider/launcher,
accurate ABI/feature negotiation, presentation and release packaging.
Exit: integrated non-title smoke and private launcher readiness; no
unsupported behavior reported as success.

## V07 — title initialization
Explicit private inputs and controlled launch; diagnose remaining actual
title requirements from receipts and revisit a base milestone only for
concrete newly discovered requirements.

## V08 — gameplay and optimization
Measured performance, correctness, stability, resource pressure and
expert code optimization on the real workload. No performance claim
without matched evidence.

## Working rules
CI for portable correctness; physical laptop for hardware-dependent
behavior. Reuse accepted receipts, maintain forward progression, and do
not promote a milestone while its production exit requirements are open.
No percentage estimate based on test counts. Completion is determined by
the exit criteria, and title-specific unknowns are resolved during V07.

## Accelerated development and qualification (2026-12-01)

Maintain the same sequential V00–V08 exit requirements. Work in coherent
subsystem batches, not one proof fixture at a time. The experimental
branch's pushes run Native Vulkan Fast: locked native build and portable
unit tests, Python checks, and strict MinGW linking/import checks for
all Xbox fixtures. Superseded fast jobs for the same ref may be canceled.
This is not a GPU execution receipt. Full Foundation (including Wine)
and Compiler Contract suites remain intact as pull-request and manual
workflow gates, to be run on the chosen milestone candidate revision
before acceptance. Manual Foundation must retain wine_bridge=true for
closure. A green fast gate never substitutes for the full gates. A
blocked external compiler fetch is an unresolved gate, not a pass.
No protected-branch settings changed. The new fast workflow itself
requires a successful first run before relying on its results.

At each milestone: inspect and reconcile the existing production path,
implement the remaining mutually dependent capabilities together, add
focused positive and negative controls, review the combined change,
run full hosted gates and one consolidated physical qualification.
Reuse prior receipts only for unchanged contracts; run targeted
regressions when shared code changes. If a hardware failure occurs,
resume only the failed stage after proving unchanged binaries/sources.
Do not require the maintainer to launch a game until V07 and explicit
approval. Do not equate development speed with acceptance or delete
existing evidence. Keep unrelated backends unchanged.


## MVP-first execution policy (maintainer direction, 2026-12-01)

This supersedes the requirement to exhaustively finish each subsystem before
working on higher layers. The original V00–V08 production exit criteria and
accepted evidence remain unchanged; an MVP pass is a separate, narrower
checkpoint, not full milestone closure.

1. V02 MVP: bounded correct resource allocation, lifetime, checked memory
   transfers and necessary guest backing. Defer advanced sparse aliasing,
   general residency and zero-copy until the observed workload requires them.
2. V03–V05 MVP: integrate the existing compiler, root bindings, resource
   views, pipeline states and command paths into one executable Vulkan
   configuration. Implement missing behavior required by that path in
   coherent batches; do not extend speculative profiles or repeat accepted
   synthetic cases without a regression reason.
3. V06 MVP: reconcile required exports and feature switches, construct an
   isolated native bundle, run an integrated PE/native smoke with real
   shader output and presentation, and prepare the private launcher.
   Unsupported operations must report exact boundary/slot and stop.
4. V07 MVP: with explicit maintainer approval, run the private title and
   prioritize the first reproducible runtime failure. Repeat only the
   affected qualification and advance through initialization to gameplay.
5. V08 MVP exit: verified interactive gameplay with correct visible
   rendering and no silent D3D12 fallback. Record title scope, stability,
   resource pressure and frame timing; do not impose an arbitrary FPS target.
   Continue to full V00–V08 closure and optimization using measured evidence.

Correctness, ownership, synchronization, validation, provenance, fail-closed
unsupported interfaces and reproducibility remain mandatory. No bypassing
validation or pretending unsupported calls succeed. Reuse accepted receipts.
Fast CI for each source batch; full relevant hosted gates and consolidated
physical evidence before the launch candidate. An unavailable external
compiler or GPU receipt is an explicit blocker, not a passed gate.
No proprietary data in GitHub or public receipts. Preserve reference backend.

### Last V02 batch before MVP integration focus

Pool-owned sparse bindings now support replacing a mapped virtual tile with
an unoccupied physical tile (including a different heap), and exact repeated
mappings can complete without a queue operation. The entire transaction
is preflighted; old and new backing survive through queue completion,
and the provider marks the session failed on backend error. Guest heap
references publish only on success. Simultaneous physical aliases,
replacement of internally owned pages and taking another live virtual
tile's backing in the same transaction still reject. Portable transition
tests and focused host/Xbox fixture changes are committed; qualification
pending. No physical or title acceptance claimed.

Next action: audit integrated native configuration and production launcher
readiness, rather than broadening sparse-memory capability without a
demonstrated MVP need.
