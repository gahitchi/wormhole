# MVP Step 3E — isolated production launch orchestration

## Accepted input

Step 3D presentation run 46750413356 at d137244f08d30ec3dcf9350c03ab75ba00f7da29 passed. The previous failure was a fixture defect: frame index 2 produced red=2, green=-1, violating the native provider's [0,1] clear-color contract. The fixture now uses normalized colors, preserving the original two-frame baseline and provider validation. The identical correction is included in this branch.

## Private preparation and probe

production_launch.py prepare builds a local metadata-only launch plan from an exact sealed native bundle, pinned local compiler source, explicit device selector, capacity profile, accepted XMem binary and explicit module inventory. Provider files are staged separately under the production import names. The plan includes module hashes, manifest hashes and the selected profile. It is not a signed authorization. Revalidation checks identity, module bytes, import records, export maps and capacity. Private module paths and receipts stay local.

production_launch.py qualify builds only the repository-owned production-loader fixture and stages the verified providers in a new private directory. It uses the actual accepted XMem module for name resolution of all twelve required imports; this is not a new actual-provider transfer qualification. The test creates a native-host device under the combined feature/capacity profile. It does not execute the private module or claim rendering, dynamic title interfaces, or title window ownership. No game executable is passed to Wine. An explicit actual-title launcher is a later milestone.

## Supervision

launch_supervisor.py starts a new Wine prefix, waits for initialization to exit, starts the pinned native host, validates private readiness/arena files, translates the arena path through Wine, and supplies RPC credentials only to the fixture. The supervisor separates winepath stdout from stderr. Timeouts bound readiness, guest execution and shutdown. Host/guest stdout and stderr stream to local files. On failure it terminates the supervised processes and attempts to stop only the isolated Wine server. A structured receipt includes phase, process exit statuses, log hashes and selected failure diagnostics, without serializing RPC credentials or request payloads. Failed prefix/logs are retained. The host can report the first rejected RPC opcode/status and fatal RPC failures when diagnostics are enabled; an initial nonfatal rejection may be an intentional probe.

The older consolidated runner remains separate. These changes do not replace previously accepted receipts or claim that both launch routes have the same behavior.

## Gates

Portable actual-process controls exercise success, host startup failure, invalid readiness permissions, guest failure, missing success marker and guest timeout. Metadata controls reject changed module bytes, provider manifests, extra files, malformed capacity and title authorization. A dedicated hosted job compiles the release host and native provider, builds the production-name PE probe, and exercises the supervisor with the combined feature profile and explicit capacity on lavapipe. It also checks actual invalid-capacity failure and isolated cleanup. The hosted probe does not load actual XMem or invoke the pinned shader compiler.

The full hosted shader consolidation remains blocked by upstream compiler authorization. Do not fetch an unauthorized substitute, distribute private compiler inputs, or label this failure a code regression. A locally available exact pinned checkout can support the later combined physical gate.

The new orchestration gate is pending qualification at implementation time.
