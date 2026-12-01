# V05 graphics implementation pass and pending hardware queue

V05A-D3 accepted hardware evidence is unchanged. Do not repeat these gates
unless a regression requires it. This pass extends the bounded native
graphics path; no production guest PSO ABI or title launch is claimed.

| Gate | Hosted evidence before final integrated run | Physical status |
| --- | --- | --- |
| D4 configured state | Foundation 46636714593 / compiler 46636583811 passed | pending |
| D5 persistent depth | 46648991640 depth step passed; six draws, eight rejection controls and mutation rejected | pending |
| D6 stencil / MSAA | Native four-sample implementation; original offset scissor readback failed; boundary guard a5e100b under CI | pending |
| E1 translated VS/PS | compiler 46639112532 passed | pending |
| E2 flat linkage | compiler 46639735062 passed | pending |
| E3 smooth linkage | compiler 46644560729 passed | pending |
| E4 vertex fetching | compiler 46645058904 passed | pending |
| E5 translated bindless | compiler 46649251661 passed; software execution four draws, two source sets, fallback and mutation checks | pending |
| E6 translated mesh | compiler 46649251661 passed compile/lower, actual software execution BLOCKED by LLVM 20.1.2 driver abort | pending |

Latest integrated code run: foundation 46649860868 / compiler 46649860789
at a5e100b. Consult actual run results, not just this inventory.

Run `tools/native-vulkan/qualify_v05_graphics.sh PINNED_LEONIDA_GIT_REPO PREVIOUS_QUALIFIED_SHADER_DIR`.
One build and nine independent physical gates; strict translated shader
profiles, explicit device identity and synchronization validation. Compiler
or build prerequisite failures stop early; independent GPU gate failures
are recorded in gates.tsv and do not skip other gates. A failed gate retains
the build and logs. A fully successful run removes only its own temporary
target. No title launch, package installation, or proprietary data.

Remaining generality: arbitrary input layouts and indexed/indirect guest
arguments, general stage interfaces and wave semantics, full descriptor
types and lifetimes, persistent multisample/stencil resources, depth format
coverage, task/mesh families and production PSO cache/guest integration.
The bounded graphics evidence can support V06 adapter work without claiming
that all Xbox graphics operations are implemented. The reference D3D12
backend is unchanged.
