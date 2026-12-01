# V06B — Persistent native session

The same VkInstance, VkDevice, graphics/compute queue, timeline semaphore,
validation callback storage and driver pipeline cache are owned by one
explicit session across calls. No per-submit device creation. Feature
requirements are checked against the enabled mask before execution.
The original CLI and stateless ABI remain supported. The shared cache
is borrowed by each batch; only the session destroys it. Pipeline
objects and resources are still batch-local, so cache reuse is not
a claim of zero pipeline builds or persistent guest objects.

The C fixture checks three independently computed readbacks on one
session, exact Vulkan timeline progression, invalid capacity and stale
handles. Device/callback/loader destruction order is explicit. Backend
errors poison the session; a failed submission never publishes output.
The initial registry serializes all sessions (maximum eight).
No title-facing Xbox ABI is implemented or claimed. Hosted CI pending.
