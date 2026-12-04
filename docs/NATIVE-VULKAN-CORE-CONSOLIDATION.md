# Core consolidation — production interfaces

Base: ef73a01f148af160b184f56e9b1f36c00811e3dd. This workstream does not
replace the D3D12 backend or authorize any new shader semantics.

## First increment
- Registry membership is separated from per-session execution. Opaque IDs
  never reuse; a cloned slot is invalid after close has taken its value.
  Close retains its capacity charge until device shutdown.
- The raster family cache is bounded by both 128 resident families and
  64 MiB retained shader payload capacity. Live families are pinned by
  guest handles; idle families are FIFO pressure candidates. Driver
  pipeline memory is not measured by this payload limit.
- Timeline wait observes the real semaphore counter before blocking.

## Remaining exit requirements
- Cross-queue dependency graph, resource-specific retirement and hazard
  tracking (current queue and synchronous buffer paths remain conservative).
- Unified allocation/ownership accounting for placed, sparse, native and
  addressed resources; residency must preserve exposed GPU addresses.
- General bounded compiler work scheduling, exact persistent cache
  identities and eviction; device-specific driver pipeline cache.
- Device capability negotiation, per-context fault isolation and recovery,
  structured telemetry and end-to-end software plus physical qualification.

This is an implementation checkpoint, not a declaration of full core closure.
