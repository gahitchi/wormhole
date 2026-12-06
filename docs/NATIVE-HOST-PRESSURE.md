# Native host RAM admission and snapshot pressure

Extends the existing Store allocation and managed-residency paths. The live
Linux MemAvailable estimate is separate from Vulkan per-heap budget estimates.
No driver usage is subtracted twice. Runtime sessions on non-CPU Vulkan
devices on Linux default to a 1536 MiB system reserve; synthetic sessions
retain their original behavior. WORMHOLE_NATIVE_HOST_RESERVE_MIB accepts
0..8192 (0 disables). It checks allocations on non-device-local heaps and
all heaps for CPU/integrated devices, plus all CPU eviction snapshots. This
is a conservative preflight, not a memory reservation, cgroup-aware limit or
process RSS guarantee. The driver and title have allocations outside Store.

WORMHOLE_NATIVE_SNAPSHOT_LIMIT_MIB accepts 0..512, default 16; 0 refuses new
snapshots. Explicit MakeResident/Evict and automatic managed buffers share
the same limit. Batch eviction checks total new snapshot bytes before changing
any residency. RAM pressure does not trigger migration into more RAM.
Retirement, contents preservation and exposed-address restrictions remain
unchanged. No migration of live BDA buffers or arbitrary images is implied.

Unit tests exercise parser and arithmetic; the existing managed Vulkan
control now refuses eviction with a zero snapshot limit, verifies contents,
and checks a forced RAM refusal before proceeding with the original copy and
restore qualification. Physical title execution and RAM peak measurements
are still required. This is a foundation for bounded residency, not a
complete world-streaming implementation.
