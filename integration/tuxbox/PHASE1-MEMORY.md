# Phase 1 — memory architecture

First batch:
- XMem #367 (f14905bf): create pagefile sections committed first, fall back to reserve and commit-whole, then per-view commit as before. Per-section cold initialization lock publishes only after commit decision, retaining lock-free reads. This is a latency change, not measured RAM reduction.
- D3D12 #384 (8aa4339b): coalesce overlapping and adjacent descriptor ranges and subtract already covered read-only ranges. Avoid duplicate walks and temporary Arc vectors. Exact upstream descriptor implementation and tests, preserve local placement and submit code outside exact matched anchors.
- Compose public provider source and all 12 review stages in a new CI job, then typecheck combined XMem/D3D12 tests. This is NOT a reconstruction of the local three-pin engine or its 16 private staged changes. Do not copy private files/receipts to GitHub. Separate local manifest comparison and build remain required.

## Audit and next actions
| area | evidence / constraint | next action |
| --- | --- | --- |
| physical pages | saved 64 KiB copies preserve guest bytes when remapping; cannot drop them blindly | measure logical token backing, saved capacity, section ownership and deferred holds separately |
| native pipeline ownership | cumulative successful callbacks do not mean simultaneously retained native objects | audit wrapper release and driver ownership; measure live count before eviction |
| descriptor retirement | time-based grace holds resources for in-flight work | require fence proof before reducing lifetime; do not lower grace arbitrarily |
| render heap | logical owner plateau 3.09 GiB; no expansion/failure | retain; do not reclaim committed guest ranges |
| placed textures | compact digest already GPU qualified | retain provisionally; measured memory benefit unresolved |
| readback | #392 retains up to 1 GiB per queue for 2 seconds | assess global byte cap and retirement first; do not import default blindly |
| physical RAM | anonymous private pages and swap dominate | collect aggregate smaps categories and allocator ownership, not proprietary data |

Validation policy: source composition and CPU controls on GitHub; one local combined compile, focused XMem page/alias and buffer-import/placement controls when affected; one guarded title run. No repeated broad qualification for unchanged components. No new runtime or performance claim until measured.

## Aggregate XMem attribution
The existing TUXBOX_TRACE_XMEM_BACKING=1 sampler runs on hold changes at most every five seconds. Extend that same scan with saved page length and capacity, backing-kind page counts, deduplicated logical section capacity, initialized capacity, and whole-commit capacity. No additional polling thread; no guest addresses or content. If section-set allocation fails, section_complete=0 and those section totals are partial. These counters overlap and are not physical RSS, VRAM or commit charges; the sampler can miss intervals without hold changes. Keep the existing line for compatibility. Default-off.
The descriptor host control runs the exact generic upstream map tests, excluding only the Windows COM heap constructor, plus 512 pointwise range-union/subtraction comparisons. It does not substitute for GPU resource/fence correctness.

## Bounded readback and pipeline ownership
Inspired by upstream #392, reuse only the readback buffer (not its command allocator/list), exact size, same queue and device, after successful publication and completed native fence. Keep at most one spare per queue and 64 MiB total aligned logical idle capacity across the process; expire after one second using the existing publication worker's timed receive only while it has a spare. WORMHOLE_READBACK_REUSE=0 disables retention. Larger readbacks remain unpooled and unchanged. In-flight allocations are not capped: blocking submission without proving dependencies can deadlock. No guest publication skip or new baseline behavior in this port. Buffer reuse can cost up to the idle budget in extra logical capacity and is not a measured physical RAM saving.
Release upload scratch larger than 16 MiB after the texture-change scan (also on error), before recording GPU uploads; changed payloads own their bytes. This caps retained scratch per transfer, not peak memory or allocator RSS. Large repeated reads may allocate again. 
Pipeline proxy bytes are charged after successful allocation and before pointer publication, and released on final COM Release; separate WORMHOLE_PSO line does not alter the existing six-category memory format. It cannot measure native driver allocations or objects retained independently by command lists. WORMHOLE_READBACK reports independent logical idle and outstanding recording bytes, and creation/reuse events for successfully recorded readbacks; failures and physical residency are not inferred. No additional polling thread. 
Physical-page saved contents and held arenas remain intentionally unchanged until backing attribution shows which retention is material. Descriptor retirement is not shortened without native fence evidence. Native pipeline objects remain guest-owned; deduplication requires exact native descriptor/state identity and valid lifetimes. Do not equate aggregate callbacks with simultaneous object count.

## Local XMem variant reconciliation
Local qualification stopped before compilation: the private engine already contains the exact committed-first handle from #367 (blob 16feac5d). The port now recognizes both exact function-boundary variants, applies the same per-section initialization lock and publish-after-commit ordering, and preserves all other source bytes. The local variant already has the Wine query optimization; do not claim that optimization as a new local performance gain. CI tests both pinned sources and rejects changed or already-applied functions.
