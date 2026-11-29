# 0013A — Deferred first backing (experimental, default OFF)

Most urgent memory objective: do not allocate native backing for unused sampled reserved textures during global cache flushes.

Enable only in qualification using `WORMHOLE_DEFER_UNUSED_BACKING=1`. The selection is under the submission lock and preserves explicit CPU writes, committed and already backed images, requested whole mip chains, writable resources, pending-publication exclusions, and all known held work (process-wide conservative guard). If every eligible texture is deferred, perform the original global scan rather than lose its side effect. Never enable the separate upstream lazy scan mode as a substitute.

The guard does NOT prove safety for every descriptor mutation or untracked in-flight path. Do not enable by default or run the title with this candidate until focused GPU tests establish the relevant invariants. Bindless full-heap gathering still backs every named image. No memory savings claim.

CI reconstructs 0010 and 0012, applies 0013A and runs the exact selection predicate with 384 combinations and the committed control. Windows typecheck includes an ignored strict RTX 4050 hardware test. This test exercises actual PlacementMemory::flush, explicit writes, back+refresh, a pixel-exact native readback and known held-queue fallback. It does NOT submit a real provider command list through submit() or reproduce a late descriptor mutation behind a label. A further fixture for that interaction remains mandatory before enabling in the title. No skip allowed in the new ignored fixture.

Local qualification should run only the new fixture with a verified PCI ID, external timeout and isolated provider build. Use existing lab build tooling and preserve receipts. No title files required.

Next: more precise descriptor reach only when compiler or runtime can prove it, with conservative whole-heap fallback for dynamically indexed descriptors. Do not infer unused resources merely from descriptor-only attribution. Then inspect render heap lifetimes and transient staging peaks. Keep 0012's CPU improvement separate from any claims of memory reduction.
