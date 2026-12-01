# MVP Step 3 — production launcher integration

## Accepted input

Step 2 exact revision dc7d722f3fea645aae51d84c7d7acd341e6a8364 passed
Native Vulkan Fast run 46744749273. Portable tests and PE link/export
inspection passed; Wine exercised actual versioned root signature
serialization, three VM address profiles, implicit device configuration
and explicit range admission against the native host. This reuses the
physical Step 1 receipt; it does not extend it to title execution.

## Production-name provider overlay

The isolated synthetic bundle intentionally names its provider
d3d12_xs_native.dll. The actual loader requires d3d12_xs.dll. Do not copy
an arbitrary reference binary into that location or overwrite the user's
existing installation. The new production_overlay.py prepares a separate
private directory with exactly:

- d3d12_xs.dll: byte-identical copy of the exact native bundle provider
- xmem.dll: the already accepted actual XMem binary, verified against
  the accepted SHA-256 and the twelve required imports plus nine backing
  extension ordinals
- manifest.json: backend, exact revision, bundle manifest hash, provider
  hashes and scoped static import inventory; title execution false

The input bundle must itself pass exact inventory and hashes. The local
private modules are inspected in read-only mode; none is copied or
executed. Additional recognized provider dependencies or unavailable
symbols fail closed. No existing game tree, Wine prefix, reference
launcher or shader cache is changed. The manifest is a local integrity
receipt, not a signature or authorization token. Re-audit actual
modules before any later launch. The overlay alone is not a loader
configuration, nor an executable title launcher.

## Hosted loader test

An independent synthetic executable links directly against the three
reviewed imports under d3d12_xs.dll. Verify its PE metadata before Wine
execution; the fixture verifies the selected local module path and
name/ordinal identity, configures the VM range, serializes a real root
signature, and creates/releases an actual native-host device on lavapipe.
Select d3d12_xs=n and d3d12=b explicitly; the latter is CPU metadata
serialization only, not a desktop graphics device. Keep fake XMem
out of this isolated loader directory. Hosted tests also cover overlay
mutation, extra DLL, missing export, wrong XMem hash and unknown
provider rejection with mock files. Actual XMem bytes never enter CI.

## Next integration boundaries

- Bind the production-name overlay into a distinct private stage and
  explicit Wine/Proton launch selection without altering the reference.
- Qualify combined XMem short-access/writeback and native graphics/compute
  in one profile. The consolidated synthetic profile deliberately rejects
  the XMem access/writeback flags; do not simply remove these checks.
- Resolve real factory parameter variants and title window/presentation
  lifecycle, shader package acquisition and runtime capacity. Synthetic
  128 MiB budget and 8x8 presentation are not production defaults.
- Establish deterministic host/guest termination and first unsupported
  API diagnostics with an isolated run receipt. No arbitrary fallback.
- Only proceed to private title initialization in the later gate.

This branch is stacked on the accepted Step 2 branch. No merge or
title execution has occurred.
