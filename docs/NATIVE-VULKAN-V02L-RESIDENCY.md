# V02L — reclaim idle physical arenas under pressure

The persistent allocator used to retain the entire shared arena until
session shutdown. On admission failure, try reclaiming it only when no
live suballocation exists. Retained placed views keep their backing heap
live, including after the public heap handle is closed. Drain pending GPU
work before releasing the empty VkBuffer and VkDeviceMemory, update the
physical counters exactly once, then retry admission once. No live
resource relocates, no stale handle is resurrected, and a new arena is
created lazily when required. An oversize suballocation now rejects
before creating an arena. Existing static and V02K live budget checks
remain in force. No new Vulkan feature requirement.

A bounded 64 MiB runtime-capacity gate uses a 32 MiB arena and 40 MiB
host allocation to force deterministic pressure (not actual VRAM
exhaustion). It checks oversized rejection, retained-view protection,
byte-exact data before reclaim, stale handle rejection, one physical
trim, recreation and byte-exact data afterward. No Wine or compiler
translation dependency for this test. Hosted and physical results
pending.

This is safe reclamation of unused physical capacity, not full residency.
Guest MakeResident/Evict semantics, sparse page mappings, live resource
migration, and true physical alias coherence remain open; do not report
V02L complete based on this gate. No title execution.

## Physical acceptance (maintainer receipt, 2026-12-01)

Revision b9e7cdb2aef82dda3c81946e9288dc53dce1e0ef on 10de:28e1.
V02L ARENA PRESSURE PASS live_rejected=2 trim=1 recreated=1
stale_rejected=1 bytes=128, exit 0. Freed 33554432 bytes.
Host log SHA-256 b83ad2dae17face13a6dadab4447a5fd6227394d295dd6d1a1809904ea06ae23.
Accepted for idle arena trim under bounded static capacity, not full
residency or actual driver memory exhaustion.
