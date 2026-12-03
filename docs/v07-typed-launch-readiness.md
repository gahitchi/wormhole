# V07 typed Vulkan launch readiness

## Immutable software-qualified baseline

- Source: `8901b8fde53db08b267bafecc8cd6623310cbecd`
- CI: https://github.com/gahitchi/wormhole/actions/runs/47133364848
- Software Vulkan job: 144348776336
- Guest ABI and real guest-to-host execution job: 144348776322
- Guest log artifact: 15740120080; software log artifact: 15738311207.
- Parent publication checkpoint: `9a83271463694beee25e57deb9a37052fe819664`.
- The baseline is 76 commits ahead of that publication checkpoint. This is a separate development branch, not a merge or replacement of other contributors' branches.

## Evidence and bounds

The baseline compiled the provider and exercised actual guest code through Wine, native-host RPC and CPU Vulkan (Lavapipe), with synchronization validation enabled. The public fixtures are not the title.

| Verified profile | Receipt |
| --- | --- |
| Static sampler and image descriptors | 128 bytes, opaque-white border, four invalid cases |
| Mixed image/CBV/sampler tables | 512 bytes, two snapshots, direct and placed backing |
| Guest capture and deferred ownership | one snapshot, one deferred execution, five rejected inputs |
| Guest-to-host compute | 256 bytes |
| Addressed CBV refresh | 512 bytes, fresh on each submission |
| Linear texture partial writes | 256 bytes, preserved padding |
| Raw linear SRVs | 1D and 2D, 256 bytes each |
| Raw tiled SRVs | plane and nonzero array base, 256 bytes each |
| Ordered external transfers | mixed image and buffer submissions, copy-to-CBV and writeback dependencies |
| Native raster | 64 color bytes, two draws |
| MSAA color resolve | four samples, 64 color bytes, two resolves |
| Full depth/stencil clears | two executions, invalid aspect/value/backing rejection |
| Depth-tested draw | 64 color bytes, four draws, LESS/write and occlusion verified indirectly by color |
| Native WSI | two rendered and two guest-backed frames, checked tokens and source pixels |

The additional comparison profiles (LESS_EQUAL, GREATER, GREATER_EQUAL with writes; LESS and GREATER without writes) are implemented at `37d821a81800b5fce7ce6e5150543cbba8ad5fdf` but must pass their own CI. Do not equate branch HEAD with the baseline.

## Offline work and release gate

- Check both jobs against the exact commit, not a branch-name-only result.
- Fix failing controls; do not remove validation or relax expected values.
- Preserve the existing D3D12 backend and other contributors' branches.
- Review title-specific shader/root identities, descriptor coverage and actual prior blocker receipts before expanding compatibility. Synthetic profiles do not establish coverage of every title shader or API.
- The CI guest job packages the built native-host, compiled provider DLL, public controls and fixture runner only after guest execution succeeds. Verify SHA256SUMS, REVISION and BUILD-INFO; the software job must independently be green on the same revision. The artifact is not a game distribution or a full runtime installer.
- Host and guest binaries are built with pinned Rust 1.85.1 and the recorded MinGW compiler. CI binaries may have system-library requirements; verify them on Arch, or rebuild the pinned revision locally.
- Production inputs remain local: legally obtained title files, matching private compute package and reflection manifest, matching raster package, original runtime dependencies, and correctly mapped title drives. Do not publish title binaries, shader assets, raw memory or credentials.

## Feature gates

Synthetic tests opt in to the following supported paths. Do not automatically enable every gate in a production launch without reviewing exact resource and shader coverage.

- Host: WORMHOLE_NATIVE_RETAIL_COMPUTE (package path), WORMHOLE_NATIVE_RETAIL_BINDINGS (manifest path), WORMHOLE_NATIVE_RETAIL_PSO (matching raster package path).
- Guest: WORMHOLE_NATIVE_RETAIL_TYPED_GUEST=1, WORMHOLE_NATIVE_RETAIL_TYPED_ADDRESS_SYNC=1, WORMHOLE_NATIVE_RETAIL_TYPED_TEXTURE_SYNC=1, WORMHOLE_NATIVE_RETAIL_TYPED_MIXED=1, WORMHOLE_NATIVE_XG_CONTROL=1.
- Both processes for optional depth profiles: WORMHOLE_NATIVE_RETAIL_DEPTH_TEST=1.
- Host presentation: WORMHOLE_NATIVE_PRESENT=1, optionally WORMHOLE_NATIVE_DYNAMIC_PRESENT=1.
- WORMHOLE_REQUIRE_CPU=1 and Lavapipe ICD selection are CI-only settings, not physical GPU launch settings.

## Roadmap (unchanged V00–V08 scope)

| Stage | Status | Exit gate |
| --- | --- | --- |
| V00 Architecture/upstream audit | Established; keep reconciling changes | reviewed base and conflict audit |
| V01 Native Vulkan foundation and CI | Implemented and exercised | pinned build, API features, validation |
| V02 Memory engine | Bounded profiles exercised; broader title coverage open | real resource allocation, residency, mapping, pressure |
| V03 Shader engine | Supported translated profiles exercised; title coverage incomplete | exact retail binding plans and shader execution |
| V04 Command translation | Mixed supported profiles software-qualified | ordered commands, lifetimes, copies, synchronization |
| V05 Graphics pipeline | Supported draw, clear, resolve, presentation software-qualified | broader title pipeline/descriptor compatibility |
| V06 Runtime integration | Guest-to-host route exercised; title-specific runtime open | exact launcher, drives, runtime dependencies, exception capture |
| V07 Title initialization | Current critical path; no successful title acceptance | software gate, reconcile and package, physical GPU and title init receipts |
| V08 Gameplay optimization | Not started as a qualified gameplay phase | stable playable title, performance and memory measurements |

### Laptop-independent remaining gates

1. Qualify new comparison profiles and preserve both CI logs and binaries.
2. Reconcile independently developed changes against the exact qualified source; review conflicts instead of merging blindly.
3. Audit previous title failures against actual descriptor/root-signature/shader coverage and prepare targeted fixes where public fixtures suffice.
4. Verify launch prerequisites and assemble a pinned candidate with reproducible commands and explicit feature gates.

### Physical acceptance (not covered by GitHub CPU Vulkan)

1. Select the RTX 4050 explicitly; check driver/ICD, VRAM and disk headroom, verify hashes or rebuild. Run public controls with hardware-required selection and validation.
2. Validate local title dependencies and private shader manifests; capture the original executable's startup log and native-host receipts.
3. Progress past previous allocation, pipeline/descriptor and initialization failures using actual new receipts. Require original-title draw and presentation provenance; synthetic frames do not count.
4. Require loading completion and interactive gameplay before declaring launch success.
5. Begin V08 performance work using frame times, memory usage and stability; do not infer FPS from CPU Vulkan fixtures.

The existing D3D12 path stays available as a separate fallback. No Xbox emulation or gameplay completion is claimed.

## 2026-12-03 follow-up: depth comparisons and title inventory

Revision `37d821a81800b5fce7ce6e5150543cbba8ad5fdf` passed both jobs of [run 47134260070](https://github.com/gahitchi/wormhole/actions/runs/47134260070). All six supported depth comparison/write modes are software-qualified. This supersedes the earlier static-sampler branch software baseline for the tested source, not physical title acceptance.

The original published handoff (`qualification/v07-linear-typed/README.md` and `shareable-summary.json`) records 42 created compute PSOs, 32 known physical plans, one image-only plan, 10,241 slot 57 serialized-graphics refusals, zero completed title dispatches/draws/presents. The other 31 mapped plans require samplers; actual live resource shape, sampler state, and execution coverage remain unmeasured.

### Offline inventory tool

Build from the checkout with the pinned Rust compiler:

```sh
cargo +1.85.1 build --manifest-path crates/wormhole-vulkan/Cargo.toml --release --locked --bin retail-compute-audit
crates/wormhole-vulkan/target/release/retail-compute-audit "$ABSOLUTE_PACKAGE" "$ABSOLUTE_BINDING_MANIFEST" > compute-admission.json
```

If CARGO_TARGET_DIR is set, use its release directory instead. The command consumes the existing local exact WHCSO1 package and matching manifest, without creating a Vulkan device or changing inputs. It reuses the runtime parser and classifies missing physical plans, non-float or absent images, and unsupported static samplers. It reports per-entry descriptor counts and required sampler LOD-bias limit. The report is static admission evidence only; it cannot establish Vulkan capabilities, mapping correctness, resource ownership or title execution. CI exercises a public fixture and rejects a mutated identity. The actual private inventory is not available here and has not been audited by this new tool. Keep private packages local; review even metadata before publication.

### Reconciliation boundaries

- `mvp/consolidated-launch` at `c49e1a11d5f6ca932eb9b8d6bbe31e0b909404a3` documents the separately qualified launcher orchestration and local compiler dependency.
- `mvp/production-launcher` at `fcd146e02eaaea32c3ccc9002b8da1fd00ab4cf1` documents isolated production-name overlay and actual-XMem acceptance boundaries.
- `experimental/v07-live-descriptors` at `f134adfa942b1058bd7f43cacf3c3d0703fd30fb` records a distinct hardware descriptor fixture. Do not equate this with title execution.
- These branches have been reviewed by their documented scope; no merge was performed. Exact combined source reconciliation still requires review of overlapping provider/host implementations and the local source export. Reuse existing launch supervision rather than introducing a competing launcher.

Slot 57 is still explicitly unsupported. Its bounded header fingerprint and caller RVA are insufficient to reconstruct the serialized graphics ABI. No fabricated PSO or false success is permitted. Prioritize a verified contract and evidence of the fallback, not arbitrary descriptor guesses. The next title launch needs to distinguish serialized PSO refusal from subsequent direct/stream PSO creation and the actual first fatal failure.

## Typed production overlay and candidate integrity

The typed qualification workflow builds the current `guest/xbox-native-provider.c` using its explicit seven-export definition, rather than the older MVP fixture provider. The earlier artifact at `fb3558a705af15aac77c698d5ee4a7b561dbfd06` predates the required export check and must not be used as a title launch provider.

The new artifact format includes the host, offline inventory auditor, production DLL, four public PE controls, fixture runner, REVISION, BUILD-INFO and SHA256SUMS. Verify the exact revision and both successful CI jobs on GitHub before using an artifact. Its checksums establish local integrity against the supplied manifest, not authenticity or independent proof of execution.

From a clean checkout of the exact accepted revision, with the candidate artifact extracted into a new private directory:

```sh
python3 tools/native-vulkan/typed_candidate.py \
  --bundle "$CANDIDATE" --revision "$REVISION" --ci-run "$RUN_ID"

python3 tools/native-vulkan/production_overlay.py \
  --bundle "$CANDIDATE" --revision "$REVISION" \
  --typed-ci-run "$RUN_ID" --software --xmem "$XMEM" \
  --module "$MODULE" --out "$NEW_OVERLAY"
```

Repeat `--module` for the reviewed module inventory. The software flag records the artifact's qualification provenance; it does not select the physical launch device. The overlay tool uses the established accepted XMem hash and import audit; it copies only the two provider DLLs into a new directory and checks the resulting hashes. It does not execute the game, change the existing installation or establish hardware qualification. The existing MVP bundle route retains its original contract.

## Typed launch environment preflight

The existing `observe_v07.py` hardware acceptance gate remains unchanged. It does not accept a software-only typed artifact as a replacement for the previously hardware-qualified bundle. The new `typed_launch_plan.py` prepares a private plan, without starting Wine, a Vulkan device or the title. It checks the candidate and overlay, the pinned compiler identity, the exact compute package/manifest through the packaged auditor, and private input identities before and after the audit.

```sh
python3 tools/native-vulkan/typed_launch_plan.py \
  --revision "$REVISION" --ci-run "$RUN_ID" \
  --bundle "$CANDIDATE" --overlay "$NEW_OVERLAY" \
  --compiler "$LEONIDA" --compute "$COMPUTE_PACKAGE" \
  --bindings "$BINDING_MANIFEST" --raster "$RASTER_PACKAGE" \
  --device 10de:28e1 \
  --logical-mib 4096 --physical-mib 3072 --arena-mib 2048 --reserve-mib 512 \
  --out "$NEW_PLAN"
```

The example capacity is an explicit bounded trial profile, not a measured game requirement. Review it against available physical memory and actual title allocation demand. The plan selects a physical device without retaining CPU-only CI selectors or RPC credentials. Typed features, staged XMem access, and depth testing are proposed for integration qualification, not evidence that the combined profile runs the title. It hashes the raster package but does not yet verify its shader identities. An incomplete static compute inventory is recorded as such; it does not authorize or deny execution by itself. The private plan and audit report are not public CI artifacts.

To complete the physical handoff, the exact candidate must pass the public controls on the chosen GPU, then the combined production-provider/runtime and actual backing integration gates. Verify both hosted CI jobs independently and preserve all previous accepted receipts; do not modify the old launcher's accepted revision constants merely to admit this candidate.

## Offline raster audit and physical public fixture harness

The packaged `retail-compute-audit --raster ABSOLUTE_PACKAGE` uses the real WHPSO1 parser and native raster root/module admission checks. It reports SHA-256 identities for the whole package and its five parts, and whether the root satisfies the existing guest prefilter. The prefilter is only a fingerprint: the actual retail pipeline still requires exact root and both shader byte sequences. The audit does not validate title identity, stage linkage or hardware capability, and is not a substitute for full SPIR-V validation. The private launch plan now records its result in `raster-admission.json`.

Once both CI jobs for a revision containing the device-aware runner have passed, the physical public control command is:

```sh
python3 tools/native-vulkan/qualify_typed_hardware.py \
  --bundle "$CANDIDATE" --revision "$REVISION" --ci-run "$RUN_ID" \
  --device 10de:28e1 --out "$NEW_HARDWARE_RECEIPTS" \
  --authorize-public-controls
```

This runs 18 public fixture modes, with no title or proprietary assets. It requires Wine, glslc, a working X11/Xwayland DISPLAY, an appropriate Vulkan ICD and validation layer. It uses a new isolated Wine prefix and exact GPU identity checks, rejects CPU substitution, and retains per-fixture host/guest logs and an aggregate receipt. It does not execute the game, validate actual XMem or authorize title launch. Hardware execution has not yet been performed. Existing legacy launch authorization constants are unchanged.

## Combined typed XMem software control

The new public synthetic XMem DLL is separate from the accepted runtime binary. The mixed-buffer fixture reserves distinct guest addresses and maps them to committed process backing pages through the real short-access export contract. It exercises typed descriptors, addressed buffer copies, image uploads/writeback and compute together. The test deliberately aliases two projected images to require rejection, checks guard pages and the existing partial-write/padding controls, then remaps the same guest addresses to new backing before the second submission while protecting the retired pages. It requires balanced acquisitions/releases and eight write notifications with exact per-resource byte totals. The fake DLL is excluded from production packaging and is never used with the title. Qualification is pending; actual runtime XMem behavior and combined hardware execution remain separate acceptance gates.

The raster-audit implementation at `f99d08c` failed Rust compilation on error conversion and digest formatting. Both were corrected at `47a1a69`; require successful regression on a later exact revision before acceptance.
