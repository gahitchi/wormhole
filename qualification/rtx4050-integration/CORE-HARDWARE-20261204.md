# Core hardware qualification — 2026-12-04

Scope: synthetic native Vulkan controls, not retail title execution.
Source: operator-supplied terminal summary and filtered qualification markers.
Full local logs were not transferred; no independent raw-log integrity check
or performance benchmark was performed.

- Tested source: b3223a03dbbe57da17342a3ff08c61e86aca9720
- Device: NVIDIA GeForce RTX 4050 Laptop GPU, 10de:28e1
- Driver: 620.85.02 (from operator-supplied qualification transcript)
- Software qualification: GitHub Actions run 47383395936 (success)
- Hardware summary: PASSED=18 FAILED=0 SKIPPED=0
- Hardware runner exit: 0

```text
CORE ASYNC_IMAGES PASS submissions=2 copies=3 bytes=256 independent=256 invalid=1
CORE ASYNC_RECLAIM PASS image_retirement=1 pressure_reclaim=1 independent_allocation=1 bytes=512
CORE COPY_JOIN PASS split_batches=2 dependent_fallback=1 verified_bytes=1310720
CORE COPY_LANE enabled=1 physical_queues=2
CORE COPY_LANE_SPLIT ticket=2 first=2 second=2
CORE COPY_LANE_SPLIT ticket=3 first=2 second=2
CORE DEFERRED_BUFFER_RETIRE PASS bytes=64 stale_rejected=1 accounting=1
CORE DESCRIPTOR_ASYNC PASS dispatches=1 pixels=32 independent_bytes=128
CORE INDEPENDENT_SESSIONS PASS sessions=2 stale_rejected=1
CORE MANAGED_RESIDENCY PASS evictions=2 restores=2 pending_protected=1 bytes=65536
CORE PHYSICAL_ACCESS PASS placed=2 addressable=1 independent=1 bytes=128
CORE RANGE_HAZARDS PASS independent=3 dependent=2 bytes=128
CORE RASTER_RECEIPT PASS
CORE RESOURCE_RETIRE_ORDER PASS tickets=2 immediate=1 bytes=128
```

All eighteen cases reported PASS: unit, retirement, sessions, hazards,
physical, retirement-order, images, descriptor-compute, reclaim, managed,
queue-probe, copy-join, microtile, packed-hdr, packed-5551, mip-plane,
projected-mip, raster.

Additional transcript markers: G03 mip-plane 19 cases / 228 subresources /
30932 pixels; G05 projected mip 3 cases / 30 subresources / 4917256 pixels;
descriptor-free raster verified; persistent cache save/load 14319 bytes.

Acceptance: same-family two-queue submission and join verified for the
synthetic transfer workload on the selected NVIDIA adapter. No claim of
simultaneous hardware execution, throughput gain, Intel qualification,
general cross-queue execution, retail shader translation, or gameplay.
