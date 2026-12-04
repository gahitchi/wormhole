# V07 graphical runtime and slot 74 handoff — 2026-12-04

Scope: user-reported laptop observations and offline development plan. Not production authorization, a complete mutation-coverage receipt, a gameplay claim, or independent verification of local files. No proprietary executable, shader package, raw disassembly, dump, credentials or binaries are included.

## Revisions and component identity

- Development base: `185fea06474edb2bfe521c82864133783e35845b`.
- Original pinned observer: `cffd13fc9827ec60edcbd553b682033ff638d0d9`.
- Native host bundle revision: `f899979bf8ca3be47387e8a993126b3fcf73c25e`; manifest SHA-256 `a5a895cea8c9c36c481ab6b85ebe9c33751a7ac95a6771e05860f09591fd0227`.
- Old headless Wine build baseline: `80568518cf10bbff4139e7a8d9f3db548288084d`.
- Wine upstream: `6a4bd25bb98dd0a840bef4a5ee8e8f4e07f3a987`, Wine 11.23. Same patched source rebuilt with X11 and Vulkan enabled, Wayland disabled; win64, tests disabled.
- Old title provider SHA-256: `0bd221e61a2aead37f133e3ccc16fbadb5e68c59653b89d9930d0eaaeee6af8d`.
- Newer integrated provider SHA-256: `ee4a27d029b7a59ac094d1bf468a1f89247f8e96586041845407dae85e0cff13`.
- Actual XMem SHA-256: `f261071a6334e593c4c8aad26c191c67b89bb7dc8475a963aea9a6b99afe2f17`.
- Automatic bridge and guest fixture identities: see existing `b3a6afe0-private-wine-auto-gpu.json`; newer provider contains virtual DWORD routing introduced after original title bundle. Do not mix the old provider with this bridge.
- Local integration receipt SHA-256: `0e53e9578ebe3da68151d8e0561d0c189106823dab3b1c28a54282a31a38a6d1`.
- Graphical Wine binary SHA-256 values reported by user:
  - bin/wine: `09cc75947cedaaef12ae7e308b71c85cb87e9eaeba4d751bdd55e813336667e8`
  - bin/wineserver: `e83dff9d9751aafed4afee611e7517fc82769ad532976cb85ceb51c8d9236003`
  - x86_64-unix/ntdll.so: `cbc512ea82dc518d361a6c8d52da9eeda32e7372c4c9e5f609c5bed88a1507e2`
  - x86_64-unix/win32u.so: `caa66cbec0ee256d465062f0e9a5c96b998140bc428d72012ed1c2e95f099981`
  - x86_64-unix/winex11.so: `8c67db7a3ba9141f9812f84df54397aeca8080aef73229fdc96f20481fe49c0a`
  - x86_64-unix/winevulkan.so: `d2c2a791ff73bc8c95f824347a623edf459f8e8a7e063200389c2443f14da895`

## Verified locally (reported terminal output)

1. Headless private Wine omitted X11/Wayland/Vulkan; system Wine passed the window control while headless private Wine returned null HWND, exit 11. Rebuilt graphical runtime passed window creation/destruction, exit 0.
2. Baseline native ABI, lease lifetime, cooperative XMem probe and physical RTX 4050 (10de:28e1) qualification passed with the graphical runtime. Direct/compute DWORD writes 4+4 and deferred writes 3; 83 host requests. Reused the old bridge artifacts and original source revision for this test.
3. Automatic activation passed with exact previously qualified bridge/provider/fixture, explicit_enable=0, both direct and compute and deferred tests, 83 host requests.
4. Substituting the old title provider into the automatic control failed. The newer provider passed the existing retail timestamp and allocator control (6 queues at 1 GHz, calibration pass, allocator callback registration without invocation, pool resets, DWORD and query/address controls) and retail device control (linear 1D upload/readback, linear SRV, structured SRV and addressed raw SRV/UAV).
5. Local graphical integrated observer passed preflight and launched title. Native host selected RTX 4050, 19,985-byte host log, 48 allocation contracts logged, one xmem-virtual DWORD recorded, zero unknown DWORD rejection markers, zero reported Vulkan validation errors, zero frame presentations. Guest exit 1, host exit -15 (supervisor termination), one unsupported interface marker. This is progress beyond prior graphics init failure, not successful gameplay.

## Current blocker: GraphicsCommandList slot 74

Observed return RVA 0x2484b12; vtable byte offset 0x250. Measured ABI is consistent with void Wait64BitValueX(this, uint64_t address, uint32_t comparison, uint64_t reference, uint32_t flags). Local call site passes comparison 7 and flags 1, with dynamic RDX address and R9 reference. Unsigned >= is the working interpretation of comparison 7; confirm enum/flags semantics independently before extending coverage. Two direct tail callers identified: one loads a 32-bit global reference (zero extended), one loads a global counter pointer and a 64-bit reference. Runtime address, value, ownership and producer remain unmeasured; do not assume virtual XMem ownership or that the wait is already satisfied. Repeated recoverable CLZERO faults were identified at RVA 0x04e8aaf0; they are not the immediate exit cause. Existing handler appears to continue execution; optimize only after correctness.

## Offline implementation plan

- Audit the command-list ABI and comparison/flags from available public references. Preserve the existing D3D12 backend and V07 roadmap.
- Inspect `guest/xbox-native-provider.c` (List/Queue/DeferredOp, ordered operations, snapshot_list, execute_now, execute, scheduler_drain), `guest/virtual-dword-lease.h`, `guest/virtual-memory-route.h`, `guest/virtual-lease-registry.h`, `guest/xmem-wine-vm-bridge.c` and the Wine VM lease patch. Existing lease API publishes 32-bit values; it does not yet expose an authoritative 64-bit read contract.
- Implement bounded, aligned, ownership-checked memory wait recording and execution. Preserve actual GPU/CPU visibility, command ordering and allocation lifetime. Never substitute arbitrary pointer dereferences, unconditional success, a recording-time-only check, or a scheduler-global blocking wait for a future signal.
- Extend existing ordered execution / deferred queue scheduling as needed to allow producers to progress, including CPU publication without further queue API calls. Consider list prefix/suffix ordering, allocator generation and refs, snapshot cleanup, cancellation, capacity, and timeout policy. Reject unsupported modes/domains explicitly.
- Add software controls for unsigned comparison boundaries (including high 32 bits), invalid flags/alignment/ranges, unknown/stale allocations, satisfied and delayed waits, producer progress on other queues, CPU publication, ordering before/after wait, lease release and regressions. Use CI for compile/static/unit checks. Hardware results remain pending.
- Do not overwrite the old observer's pinned hashes. New candidate binaries must receive fresh exact-identity controls and integration receipts before bounded title observation. Native host need not be rebuilt unless changes require it. Preserve fail-closed admission and existing read-only mounts and network isolation.

## Laptop-local artifacts (relative to integration directory)

Do not delete these when reclaiming disk space. These paths are supplied by the user; contents are not remotely accessible through GitHub.

- `engine-185fea06`, `engine-cffd13fc`, `engine-wine-qualification-8056851`
- `slot71-qualified.P4n3P2Z1/run` and `control`
- `xmem-http-qualified.Zp4asZx7`
- `wine-vm-runtime.rcAVqZyp` (patched source, old bridge, stock control)
- `wine-vm-graphics.RxkVNFLL/runtime` (corrected runtime)
- `wine-graphics-qualified.isnoErx0` (window logs, runtime hashes, requalification driver)
- `wine-vm-graphics.RxkVNFLL/requalify.Z5xH6TAS`
- `wine-vm-graphics.RxkVNFLL/automatic-gpu.WCkQ7pxw`
- `wine-vm-graphics.RxkVNFLL/provider-integration.mSauT7X0` (integration receipt, both control logs)
- `graphical-observer.07BYjENE` (local graphical hardware/automatic receipts, generated integrated observer and launch log)
- `integrated-title.20261204-023208` (initialization.json, execution/supervision.json, host/guest logs)
- `slot74-analysis.R0ZgAgtT` and `slot74-callers.DpQsykuW`
- Previous title config: `private-wine-title.20261204-014616/private-config.json`. Baseline external directory: `v07-codex-mvp-qualified.gt5nx361` under lab root.

Local observer procedure: start from pinned `observe_v07_private_wine.py`, use local graphical runtime and automatic receipts with exact binary/log identities and window pass, verify original title bundle/baseline/control, validate integrated provider receipt and both supervisor reports and exact regression markers, replace only the graphics provider mount record and hash with the integrated provider, then run original XMem replacement and bounded offline read-only observation. Original observer/repository unchanged. Generated local observer is NOT included in this commit.

## Next hardware acceptance (when laptop returns)

Collect slot 74 live address domain and counter values safely if still required; qualify new wait implementation using synthetic CPU and cross-queue producer controls on RTX 4050; repeat baseline, automatic, and retail regressions; update exact runtime/provider receipt identities; bounded title run; inspect next unsupported API and successful present count. Last reported disk free: 17 GiB; avoid redundant builds/prefixes. Full mutation coverage, remote memory requalification with graphical runtime, title frame presentation, gameplay and production authorization remain unverified.
