# V07 — private initialization preparation

## Accepted baseline

Use the exact previously qualified c49e1a11d5f6ca932eb9b8d6bbe31e0b909404a3
bundle and the Step 4 receipts recorded in PR #8, comment 7326843257.
No new host/provider build is necessary for this metadata and mount
preparation. Verify exact receipt hashes and existing bundle manifest,
compiler identity, provider overlay, module identities and accepted GPU.
Title execution was not authorized or verified by those receipts.

## Read-only staging and local dependency audit

prepare_v07.py verifies that the explicitly selected executable is in
the accepted module inventory and directly inside its application root.
It builds a bounded top-level layout, substituting only the two verified
provider DLLs under their production names. Case-insensitive collisions,
top-level symlinks, unsupported file types and competing graphics
providers are rejected for explicit review, not silently removed.
A bounded read-only PE dependency walk follows reachable top-level AMD64
DLL imports and checks the staged provider names and ordinals.
External imports are recorded as unresolved by this static stage, not
asserted to be missing from Wine or the system. Forwarders, nested
directory dependencies, dynamic imports and COM slots remain open.

Bubblewrap creates a disposable network-isolated mount namespace for
the fixed Python mount verifier only. The original installation is
not copied or altered. Verify the read-only mount flags, top-level
file/directory identities, and hashes of the entry, staged providers
and reachable local PE modules. No staged executable or DLL is loaded.
This is a layout check, not an execution sandbox or a claim that the
future Wine process will work inside this namespace. A mount failure
is a blocker; no unsandboxed fallback. The report is local and can
contain private paths. Do not commit the report or application bytes.

## Candidate initial capacity

Choose 4096 MiB logical, 3072 MiB physical, 2048 MiB arena and 512 MiB
live reserve as an explicit first initialization candidate, not an
estimate of the title's requirements. Require at least 6144 MiB available
system RAM, 4096 MiB free storage and 3840 MiB free VRAM on 10de:28e1
for this candidate. Actual live Vulkan heap admission remains authoritative
during later execution. The existing 1 GiB per-resource limit,
single contiguous arena, staged-copy-only XMem and restricted native
pipeline profiles remain unchanged. No promise of gameplay capacity.

## Gate

From a clean V07 checkout:

    python3 -E -B tools/native-vulkan/prepare_v07.py \
      --accepted-run "$ACCEPTED_RUN" --revision "$(git rev-parse HEAD)" \
      --entry "$PRIVATE_MODULE" --out "$NEW_PREPARATION" \
      --logical-mib 4096 --physical-mib 3072 --arena-mib 2048 --reserve-mib 512

The portable CI runs metadata and mount-command controls. The real mount
must be checked locally with the actual installation. Record a scoped
preparation receipt and inspect unresolved local dependency requirements
before building the first supervised title execution path. A separate
explicit authorization is required before actual title execution.
No title execution, actual XMem transfer qualification, or arbitrary
retail shader compatibility is claimed by this preparation.


## V07A local acceptance and V07B support reconciliation

Maintainer local output confirms revision 3eff1c9008ea227838e7f6f6024168bbb65871ff
passed with phase complete, 46 staged entries, available RAM 10975 MiB,
free storage 29858 MiB, free VRAM 5161 MiB and required VRAM 3840 MiB.
Hosted portable run 46754186377 passed. The ten reachable local modules
were inventoried. Six external support DLLs were found in the existing
TuxBox build: AcpHal (9 required imports), CHAD (5), GameInput (1),
XAPU (5), XCRDAPI (1), XG (2). All 23 required direct exports are present.
These are maintainer-reported metadata results, not runtime qualification.

The new prepare_v07_support.py selects the exact six candidate binaries
by relative location and accepted SHA-256 from the explicit TuxBox build
root. It verifies the prior preparation and accepted native bundle,
adds only these six support mounts, extends the reachable dependency
walk to check their exports, and verifies the expanded read-only layout.
No game or provider is executed; no native rebuild or repeated GPU test.
New external imports must be reviewed before launch rather than assumed
missing. Export forwarders and dynamic loading remain runtime concerns.
The previous local preparation remains accepted; this gate only adds
the changed support composition. The resulting local support.json
contains private paths and must not be committed.

Once this changed boundary passes, proceed to the supervised initialization
launcher and explicit maintainer authorization, rather than expanding
synthetic graphics coverage. Do not select competing graphics DLLs,
invent missing runtime functions or claim gameplay readiness.


## V07B acceptance and V07C initialization observation

Revision 3b0cd4a02ea2931aa4e7a978670861f58b4cc6f2 passed the maintainer's
local support composition: 52 read-only entries, 16 reachable PE modules,
all six selected support providers present in the static closure. Hosted
portable CI 46755021954 passed. Remaining external imports are system,
API-set, multimedia and input libraries. Static export coverage is not
proof that Wine resolves them at runtime.

observe_v07.py provides an explicitly approved local initialization
observation for an authorized application. It verifies the accepted
Step 4 bundle, V07A receipt, exact V07B support receipt and selected
provider bytes. The native engine remains the exact accepted build.
A new mount/network/PID namespace holds a read-only application layout,
isolated writable run directory, private Wine prefix and shader cache.
It exposes GPU device nodes and the local X11 display; this is not a
complete security sandbox for hostile software. Do not execute software
without authorization or trust. No access-control modification is
performed. The existing system D3D12 serializer remains available;
runtime loader logs must establish the actual selected modules.

The observation mode uses the existing authenticated RPC supervisor
without requiring synthetic PASS markers, and never marks title or
gameplay acceptance. The default guest limit is 120 seconds (explicit
10..300 seconds), with low available RAM (1536 MiB), low storage
(2 GiB), and log-size (128 MiB per log) guards during guest execution.
These are best-effort polling guards, not guarantees against OOM.
The accepted host still has a 60-second initial peer accept window.
No automatic fallback if the namespace, graphics driver, or Wine
initialization fails. A local initialization.json links the supervision
receipt and records guest start, phase, exit codes and diagnostics.
No title execution is performed by CI. The new observation namespace
and combined runtime behavior remain locally unqualified.

Portable tests exercise the observation/qualification distinction,
resource guard cleanup, explicit approval and mount command wiring.
Review the new revision's CI before local execution. If the owner
explicitly approves initialization of an authorized local application,
use the accepted local inputs and a fresh output directory with
observe_v07.py --authorize-initialization. Keep all private application
files, configuration, loader logs and shader outputs local.


## V07E scoped Gaming Runtime control and optional composition

The first observation at 5dcc463 loaded all eight selected providers but
exited with breakpoint exception 0x80000003. The register value
0x89240101 is consistent with E_GAMERUNTIME_DLL_NOT_FOUND, not proof of
the exact failed API. The native host did not report graphics activity.
The Wine Mono/Gecko prompt fix was accepted in hosted run 46756861819.

The maintainer independently qualified xgameruntime.dll with SHA-256
3255943209eedbaea71a54fca85166ac5b639c7dbeee6bcd05b9d082f98799ce
using the existing runtime-control.exe, a fresh Wine prefix and
TUXBOX_RUNTIME_SERVICES=0 and TUXBOX_RUNTIME_PROBE=0. The native loader
trace, exact control marker and successful wineserver shutdown were
reported. See PR #9 comment 7327587946. Acceptance is limited to tested
initialization, interface and task-queue lifecycle behavior.

An optional --runtime-control directory selects the local tested DLL
and reads its runtime-control.log. Verify the exact digest, five exports,
four direct system DLL dependencies, control marker and native load
trace; reject case-insensitive collisions. The log is corroborating
local evidence, not an authenticated attestation of the environment.
Add a single read-only mount to the existing accepted layout. No
additional engine build or GPU qualification. Keep service emulation
and probe mode disabled explicitly, including inherited settings.
Do not modify application binaries or substitute authentication,
user privileges, entitlement or licensing decisions. If a necessary
service is unavailable, stop and use an authorized implementation.
This observation does not qualify the full Gaming Runtime contract or
prove application initialization, and still requires explicit local
authorization. The new combined invocation is untested on hardware.


## V07G diagnostic acceptance and V07H service boundary

Portable CI 46759376477 passed at f85276fd623d5a5406aa43125e9ce68b901e155e.
Actual scratch-drive attachment has not been physically verified.
The preceding observation established native Gaming Runtime initialization
and subsequent networking/user interface rejections before a breakpoint,
not an exact causal chain or a graphics failure.

runtime_network_status.py is a standalone host-side Linux observation
utility. It inspects interface flags in its caller's network namespace
without external traffic. It distinguishes absence of an active
non-loopback link, presence of such a link, and inspection failure.
Interface flags do not establish routes, DNS, endpoint reachability,
Xbox connectivity or authorization. No network or identity service is
enabled in the application launcher by this change.

Run independently with:

    python3 tools/native-vulkan/runtime_network_status.py

Public GDK contracts:
- https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/networking/xnetworking/functions/xnetworkinggetconnectivityhint
- https://learn.microsoft.com/en-us/gaming/gdk/docs/features/common/user/player-identity-xuser
- https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xuser/functions/xuseraddresult

An XUser success must correspond to an actual authorized user.
Do not invent a signed-in identity, grant privileges, or substitute
entitlement checks. An isolated network is not proof of internet access.
Use the official SDK and an independently authorized application for
future service interoperability tests. No unsupported private interface
ABI is inferred from this host-side observation. The graphics backend and
accepted receipts are unchanged; title initialization remains blocked.
