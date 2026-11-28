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
