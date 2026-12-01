# Native Vulkan MVP — step 1 consolidation

## Scope and status

Source implementation is complete for the bounded synthetic integrated
profile. Hosted and physical qualification are pending. This is not a
claim that the game starts, arbitrary Xbox shaders translate, or every
Xbox ABI interface is available. The reference D3D12 backend is unchanged.

## One executable configuration

The profile is explicit and fail-closed in both the Windows PE adapter and
the Linux Vulkan host. The launcher removes inherited Wormhole flags,
selects one hardware vendor/device or explicit software mode, initializes
an isolated Wine prefix and private compiler cache, and uses the existing
authenticated transport. No alternate D3D12 provider is packaged.

The profile enables graphics, compute, inline roots, raw buffer descriptor
tables, descriptor heaps, placed textures, and native X11 WSI. Its synthetic
limits are a 128 MiB runtime budget and a 32 MiB shared device-address
arena. Unsupported sparse/async/residency/XMem combinations are rejected
rather than silently disabled. These are scope decisions for this smoke,
not removal of the separately implemented paths.

The combined guest uses one device and one direct list to:
- Allocate a placed render target and an arena-backed UAV with nonzero
  heap offset; close heap handles while views remain live.
- Build a checked graphics pipeline from translated binary-origin fixtures
  and a compute pipeline from a synthetic ACCC container via the pinned JIT.
- Dispatch two raw UAV table snapshots interleaved with translated draws,
  and copy image and compute outputs back in one ordered native submission.
- Check every one of 128 compute DWORDs, 64 rendered RGBA pixels and row
  padding; present the verified rendered image through native Vulkan WSI.
- Release all resources, requiring the native placed-image heap to retire.

The source-image readback is verified, not the physical display output.
The two graphics and compute workloads are independent; this does not
claim arbitrary graphics descriptor sampling or shared shader data flow.

## Reproducible local synthetic gate

Requires the existing pinned Rust toolchain, MinGW x64, LLVM MC,
SPIR-V Tools, Wine, Vulkan 1.3, validation layers and an X11/Xwayland
display. No automatic dependency installation or title files.

From a clean checkout of the intended revision, with the exact existing
Leonida commit available in a local Git repository:

```sh
REV="$(git rev-parse HEAD)"
python3 tools/native-vulkan/qualify_leonida_graphics.py \
  --source "$LEONIDA" --out "$GRAPHICS_RECEIPT"
python3 tools/native-vulkan/mvp_runtime.py build \
  --revision "$REV" --source "$LEONIDA" --graphics "$GRAPHICS_RECEIPT" \
  --out "$NEW_BUNDLE"
python3 tools/native-vulkan/mvp_runtime.py launch \
  --revision "$REV" --source "$LEONIDA" --bundle "$NEW_BUNDLE" \
  --out "$NEW_RECEIPT" --device 10de:28e1
```

For software execution, use the existing lavapipe ICD, add
`--software` to graphics qualification and bundle build, and replace
`--device 10de:28e1` with `--software` on launch. Use the qualified
validation layer and synchronization validation. The sealed bundle is
locally trusted, not externally signed; its manifest records exact file
hashes, compiler identity and release toolchain inventory. Do not
redistribute private caches or use an untrusted manifest as authentication.

The dedicated Native Vulkan MVP Consolidation workflow executes a focused
release-profile gate without waiting for unrelated experimental shader
profiles. It includes portable rejection tests, independent synchronization
validation control, real byte/pixel oracles and a modified-DLL rejection
before process launch. Only synthetic receipts and logs are uploaded.
The previous Native Vulkan Fast, Foundation and Compiler Contract gates
remain available and are not superseded by this narrower integrated gate.

## Step 1 acceptance and next handoff

Acceptance requires a passing consolidated release receipt and focused
physical verification of changed paths with no Vulkan validation errors.
Source integration alone is not acceptance. Missing CI or unavailable
hardware is a blocker, not a pass. Reuse earlier accepted results for
unchanged contracts.

Step 2 prioritizes production-required Xbox exports, shader container
coverage, root/resource bindings, command slots and guest memory backing.
Step 3 reconciles the actual private launcher and presentation lifecycle.
Advanced sparse aliases, general residency, general asynchronous scheduling
and broader graphics profiles are only MVP blockers if demanded by the
observed launch contract. Do not ship proprietary data, invent API success,
enable silent fallback, or launch a private title without approval.


## Qualification update — 2026-12-01

For candidate cc72ab2f608824b81134808cef288611a46e2164:
- Fast CI 46738889265 passed.
- Foundation lavapipe job 142970223087 passed; Wine job not yet accepted.
- Consolidation run 46738889419 passed portable bundle/profile tests and
  dependency installation but failed the compiler acquisition step, before
  translated graphics preparation or integrated execution. Three anonymous
  fetches returned "could not read Username ... terminal prompts disabled".
  This is not a GPU execution failure and is not an accepted full gate.

The revised workflow builds the release host before acquisition and permits
an explicitly authorized, credential-free HTTPS Git source via repository
variable WORMHOLE_LEONIDA_SOURCE_URL. The exact commit, tree and translator
blob remain mandatory; no source is republished or authorization bypassed.
An authentication failure stops immediately rather than retrying it.

Use the existing local exact compiler checkout for physical qualification
without fetching upstream. From a clean candidate checkout:

```sh
python3 tools/native-vulkan/qualify_mvp_local.py \
  --revision "$(git rev-parse HEAD)" --source "$LEONIDA" \
  --out "$HOME/leonida-lab/mvp-qualification-$(date +%Y%m%d-%H%M%S)" \
  --device 10de:28e1
```

Optional --graphics reuses an existing compatible strict compiler receipt.
The runner preserves exact bundle, build and launch logs and hash-linked
summary; only a newly created Wine prefix may be removed after successful
execution and confirmed server exit. Existing prefixes and caches remain
untouched. No game launch. Hardware qualification and the full hosted
integrated gate remain open until actual receipts arrive.
