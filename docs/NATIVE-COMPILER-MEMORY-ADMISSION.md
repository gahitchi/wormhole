# Native compiler memory admission

The graphics, compute and SPIR-V optimization paths share the existing
process-wide compiler gate. When a job memory estimate is configured, the
gate also checks live Linux MemAvailable before admitting a job. Keep
the existing concurrency and waiter caps and deadline; pressure recovery
is polled every 250 ms, without busy waiting. No change to translation,
shader acceptance, compiler identity or cache fingerprints.

WORMHOLE_NATIVE_COMPILER_RAM_MIB accepts 0..4096; zero or absent disables
this extra check. The deferred and split observation profiles select 512 MiB
per admitted job and preserve the existing 1536 MiB system reserve.
WORMHOLE_NATIVE_HOST_RESERVE_MIB supplies the reserve. Unknown available
RAM fails admission when enabled. The estimate conservatively includes
all admitted jobs plus the new job; it can double-count already consumed
RAM, and is not an RSS measurement or hard process/cgroup limit. It does
not reserve physical memory against external processes, and must be tuned
with actual peak measurements. It does not prevent all OOM conditions.

Unit tests exercise configuration limits, effective concurrency reduction,
waiter cleanup, permit release and pressure recovery without notification.
The branch is isolated so cumulative native memory CI is not cancelled.
No title execution or gameplay claims.
