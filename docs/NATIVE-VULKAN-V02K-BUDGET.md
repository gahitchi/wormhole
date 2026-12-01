# V02K — live budget admission for persistent resources

At the common Store allocation boundary, runtime mode retains its fixed
logical, total physical and per-heap guards, and additionally checks
VK_EXT_memory_budget when advertised. Each new physical buffer, image,
or shared arena allocation obtains fresh heapBudget/heapUsage. The
available headroom is min(heapBudget, heap size) minus the larger of
driver process usage and the Store's accounted heap bytes, minus reserve
(saturating subtraction). No double-charge of tracked allocations.
The default reserve is 64 MiB per heap in runtime mode. The explicit
WORMHOLE_NATIVE_LIVE_BUDGET_RESERVE_MIB=0..1024 setting requires extension
support, even outside runtime mode. Absent support in ordinary runtime
mode is logged as static_fallback. A pressure rejection returns the
existing resource limit error before allocating VkDeviceMemory; existing
resources stay intact. Shared-arena suballocations do not represent new
physical allocations and are not charged a second time.

Source contract: https://docs.vulkan.org/refpages/latest/refpages/source/VkPhysicalDeviceMemoryBudgetPropertiesEXT.html
Driver numbers are estimates and can change immediately; admission is
not a reservation or guarantee. Existing static guards and Vulkan OOM
handling remain necessary. No eviction or migration is introduced.
Only Store allocations are covered; internal shader/presentation
allocations are not individually accounted by Store. Actual pressure
handling of existing allocations and residency remain open for V02L.
CPU unit cases cover stale-low usage, exhausted budgets, reserve and
overflow boundaries. Hosted compilation and physical qualification pending.
No game launch or large pressure workload authorized.

## Physical acceptance (maintainer receipt, 2026-12-01)

Revision b9e7cdb2aef82dda3c81946e9288dc53dce1e0ef on 10de:28e1:
budget arithmetic 1/1; extension_live reserve=67108864. Physical live
budget source verified; actual live-budget rejection not verified.
The controlled runtime cap exercised static admission and arena pressure.
Do not exhaust physical memory to obtain a receipt. No title execution.
