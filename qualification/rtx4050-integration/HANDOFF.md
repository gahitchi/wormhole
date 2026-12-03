# RTX 4050 integration checkpoint

Engine `92fcd82445e223329b35abf2833cb91a4224a5db` and observer `6d64fbaa4e034cf89197b9529417523e31e67b17` produced the latest physical run. Its private directory on the original laptop is `structured-srv.yo79SaFI` under the integration workspace. The hardware, title, and build JSON files with prefix `92fcd824` contain the artifact identities and results.

The title accepted all six addressed structured SRVs at return RVA `0x4ecc821` and stopped before the first present. The next unimplemented call is **XboxDevice11Queue slot 18, GetTimestampFrequency**, at title return RVA `0x24841ac`. The pinned ABI reference is `runtime/d3d12/src/commands.rs` (`DEVICE11_QUEUE_SLOTS`) and `runtime/d3d12/src/commands/queries.rs` (`frequency`) at upstream revision `11a278a993652c6d0b39399531282d10705daddc`.

Resume in `guest/xbox-native-provider.c` at the retail queue vtable. Implement the frequency query against the active Vulkan physical device and queue family, check the guest output argument, and qualify the result through the retail queue interface. The title still needs a first frame, loading and gameplay verification. The physical qualification verified synthetic XMem transfer and loading of the accepted production module. Actual XMem transfer remains open.

The five scripts in `local-launchers/` preserve the laptop invocations. Set `WORMHOLE_RTX_WORKSPACE` to the existing private integration workspace to use an archived copy. The latest is `qualify-and-observe-structured-srv-rtx4050.sh`. It replays the saved revision. Each launcher expects the corresponding local worktrees and authorized private inputs to exist. The original scripts and private observations remain on the laptop.

The C files in `offline-checks/` are snapshots of the standalone descriptor regression checks run during integration. They use the Wine D3D12 headers. The production provider and the GPU-backed retail fixture are in the engine source tree.
