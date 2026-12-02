# V07 texture-only runtime integration

Base: 86a97ef69f38dcfbec14d310b74b3c16b2e543a3 (v07/runtime-candidate-integration).
Source: 41ebfeb3f192ef65d977dbe24dba1b9535ea7e1b (v07/texture-usage-requirements).

This branch carries only the texture query, allocation, explicit RTV,
COMMON state and usage-aware wire changes. The four production source
files were transplanted by exact matching of the original affected
sections against the published runtime base. No shared-fence, queue
scheduler, asynchronous compute, D3D12 backend, launch qualification
policy or retail ABI changes are included. The test uses an existing
private fence, because this published runtime base predates shared fences.

The focused workflow builds the synchronous provider and native host,
then runs 4K metadata, allocation, and complete pixel readback tests
without any upstream compiler or proprietary game assets. A successful
run does not imply RTX or retail title acceptance.

## Local integration boundary

Codex's clean checkpoint aa1a4d6 is not published. It contains verified
retail interface and shared-fence work that is absent from this base.
Do not reset, replace, or launch this branch as a retail runtime.
Integrate its texture-only commit by reviewed three-way merge or
cherry-pick onto the actual checkpoint, preserving the local slot 25
ABI, retail device profile, and existing fence work. Rebuild matched PE
and host binaries. Keep asynchronous flags disabled for the first
title repro. Capture the full failing descriptor and exact allocation
result if it still fails. Use actual native requirements, never a
fabricated success or size. No retail title data is required in CI.

The current candidate assumes typed single-layer, single-mip,
single-sample optimal color images. Texture sampling/storage shader
execution, typeless formats, additional subresources, and special Xbox
tile layouts remain outside this gate.

## External slot 25 consumer

A separate PE executable loads the actual compiled provider DLL and calls
slot 25 through its published base-device vtable, using an independently
declared ABI. It checks the returned pointer, both result fields, guarded
output, input immutability, mixed buffer/image aggregate arithmetic in
both orders, and all-or-nothing invalid aggregate results. The test does
not include provider source. This qualifies the published base interface,
not the unpublished XboxDevice11 retail descriptor or calling convention.

## Guarded staging helper

The new tools/native-vulkan/stage_v07_texture.py stages the exact four
production-source changes from f817161 in a new detached worktree based
on the clean local checkpoint. It does not fetch, commit, reset, change
the original checkout, build binaries or access any game assets. A receipt
records the full commit identities, patch SHA-256, staged paths and
conflicts; a failed merge remains isolated for manual review. The utility
requires the pinned source commit to be present in the local object store
and the output directory to be outside the repository. It does not certify
semantic correctness or resolve local Xbox ABI conflicts automatically.
Independent tests cover isolation, unrelated file exclusion, clean and
conflicting three-way application, dirty/wrong checkpoints and invalid
output placement. The original checkout must remain the source of truth.

## Exact-patch CI qualification

In addition to the synthetic three-way merge controls, the workflow fetches
the pinned published source commit with its sole parent and stages the
actual four-file patch against a detached worktree at that parent. It
compares the staged source blobs against the qualified published commit,
checks that only the four intended paths were staged, and archives the
receipt and merge log. This is a reproducibility check against the public
base, not an integration test against the unpublished retail checkpoint.
The external slot 25 fixture's missing GUID definition was corrected with
initguid.h; the original linker failure did not execute the fixture.

## Next title run: local handoff

Remote source qualification is distinct from the local retail runtime.
The production texture-only patch is pinned to f817161, with parent
86a97ef. Hosted runs 46941301381 and 46941981546 passed. The earlier
standalone slot-25 test failed to link; its GUID declaration was corrected.
The additional qualification workflow emits a hosted readiness receipt
only after all tests and exact-patch staging succeed. Never treat that
receipt as a hardware or title admission receipt.

When the laptop is available, use the actual checkout whose HEAD is
 aa1a4d6 (not a fresh clone of the public branch). From that checkout:

```bash
set -euo pipefail
test "$(git rev-parse HEAD)" = "$(git rev-parse aa1a4d6)"
git fetch --no-tags https://github.com/gahitchi/wormhole.git v07/texture-launch-ready
helper=$(mktemp)
trap 'rm -f "$helper"' EXIT
git show FETCH_HEAD:tools/native-vulkan/stage_v07_texture.py > "$helper"
out="$HOME/leonida-lab/texture-v07-stage.$(date +%Y%m%d-%H%M%S)"
python3 "$helper" --repo "$PWD" --out "$out"
printf 'STAGED_WORKTREE=%s/worktree\n' "$out"
cat "$out/receipt.json"
```

Stop if the merge reports a conflict. Review the staged diff, preserving
retail device interfaces and shared-fence semantics. Do not copy the public
base DLL into the retail runtime. After review, create a local commit in
that detached worktree only, then use the exact previous successful local
build recipe to produce a matched provider DLL and native host, preserving
any retail-specific exports, runtime controls, paths and flags. The public
smoke-bundle builder is not automatically interchangeable with that recipe.
Recompute the local bundle manifest and meet the existing qualification and
launch checks; do not relabel an unqualified revision or reuse mismatched
receipts. Keep experimental async flags disabled. Check RTX identity
10de:28e1 and the existing memory/headroom gates. Run the same read-only
package and prior launch profile with allocation tracing enabled. Preserve
logs, full descriptor fields, result size/alignment, frame and stop reason.
Success for this pass means actual progression beyond 0x344196, not merely
returning a non-sentinel allocation size. Do not suppress the breakpoint.

The local build and launch recipe was not included in the checkpoint report
available remotely, so this runbook intentionally stops before building or
launching. No title files or local binaries are present in hosted CI.
