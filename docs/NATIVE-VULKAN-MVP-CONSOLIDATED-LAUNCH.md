# MVP Step 4 — consolidated launch qualification

## Accepted hosted inputs

The latest orchestration revision 3ab009ec6de6a909f301bf8e6958718d5a9296a0
passed both jobs of run 46751100916 (portable and actual supervised
production-name loader). Presentation d137244 passed run 46750413356.
Capacity 765ea40 passed run 46747973364; essential interface dc7d722
passed run 46744749273. The earlier physical consolidation receipt
at 1d30e5a remains accepted for its scoped baseline. These receipts
do not establish full combined execution at the new revision.

## One build and two supervised executions

The integrated synthetic workload now uses launch_supervisor.py rather
than the older PE harness. Keep all existing required graphics, shader
compilation, readback, mixed submission, lifetime, XMem and presentation
markers. The supervisor receipt is hash-linked to the runtime receipt.
Use a fresh compiler cache and exact hardware selector. The new Wine
prefix lives under execution/execution/wine-prefix in the local run;
cleanup only after successful supervised exit and an independent wait.

qualify_mvp_local.py accepts --production-xmem with --module (repeatable)
in addition to --xmem-fixture, --dynamic-present and explicit capacity.
This performs one native release build, runs the consolidated synthetic
graphics/compute/XMem dataflow, and then prepares and qualifies a
production-name overlay using the same sealed bundle. The actual
XMem binary must match the accepted hash. Private module files are read
only for static imports and hashing; the executable in the second
run is the repository's synthetic production-loader probe. Each
execution has a distinct Wine prefix. Actual XMem transfers are not
verified by the loader probe; the dataflow uses synthetic backing.
Do not treat this summary as title execution authorization.

For the existing local pinned compiler and accepted XMem, run from
a clean exact candidate checkout with an existing X11/Xwayland display:

    python3 tools/native-vulkan/qualify_mvp_local.py \
      --revision "$(git rev-parse HEAD)" --source "$LEONIDA" \
      --out "$NEW_RUN" --device 10de:28e1 \
      --xmem-fixture --dynamic-present \
      --logical-mib 256 --physical-mib 192 --arena-mib 96 --reserve-mib 512 \
      --production-xmem "$XMEM" --module "$PRIVATE_MODULE"

Optional --graphics reuses the compatible existing strict graphics
receipt. The chosen sizes are a bounded qualification profile, not
estimated gameplay requirements. The summary links the integrated
receipt, supervisor receipt and actual-provider loader receipt, and
records title_execution_verified=false and actual_xmem_transfer_verified=false.
Failures retain logs and the isolated prefix.

## Hosted gate

The original full workflow still requires the exact compiler. It now
has a portable readiness job and on the Step 4 PR runs the full GPU
job only when an authorized source URL is configured. A skipped
full job is not a GPU pass. Manual and original branch workflows
retain the original acquisition path. Do not retry the known
unauthorized fetch on every Step 4 commit or republish compiler data.
The full combined software run, when enabled, exercises the dynamic
presentation mode and explicit 256/192/96 MiB profile. Portable wiring
tests check that the combined supervisor receives the exact flags,
that the synthetic provider is separated from the sealed bundle and
that missing native markers reject a receipt. They do not execute Vulkan.

## Consolidated optimized candidate

Use `--cargo-profile native-tuned` on the same local qualification
command to select thin LTO and one codegen unit. Standard release is
still the default. The profile is recorded in the sealed build inventory,
bundle manifest, integrated receipt and qualification summary; the
legacy accepted manifests remain readable. Ambient Cargo profile and
Rust flag overrides are filtered, but the local Cargo configuration
and toolchain must still be trusted. The profile comparison CI builds
both profiles from the same source and compares synthetic workloads
on software Vulkan; it does not establish hardware or gameplay speed.

The optimized branch runs the complete tuned hotpath fixture suite,
portable repository audit, and the optional full translated MVP gate
when the authorized exact compiler is configured. None of these
automatically admits a new revision to the existing V07 title
observation path. Its reviewed exact-revision receipt checks remain
unchanged.

## Acceptance

Require the exact current revision's successful portable readiness and
one local consolidated hardware summary. If a changed boundary fails,
fix that specific boundary and requalify it. Do not re-run every
historical synthetic gate. Actual-provider transfer integration and
title-specific launch requirements remain explicit unresolved risks.
After this gate, proceed toward the separate V07 title initialization
checkpoint only with explicit maintainer approval. No title execution
has occurred in this step.
