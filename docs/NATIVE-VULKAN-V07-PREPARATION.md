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
