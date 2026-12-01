# V04D command lifetimes, split transitions and grouped execution

Baseline 31779023fa7a914efaf772aeff25cb2de9f199bc: foundation
46627041784 and compiler 46627041911 successful. Hardware combined gate
still pending. No new hardware regression requested for unchanged fixtures.

New command stream events:
- 15 source heap, source slot, destination heap, destination slot, count.
  Checked same-kind descriptor range copy with source snapshot.
- 16/17 list, resource, before, after: matched split transitions.
  Conservative full memory dependencies at both halves. Access to any
  overlapping alias between halves, mismatched ends and unfinished
  transitions reject. This is a safe restricted buffer subset, not
  asynchronous Vulkan event-based split barriers.
- 37 count, list IDs (1–6): one queue batch of distinct closed lists in
  supplied order. All allocator generations and in-flight identities
  checked before replay. Guest fence serial advances once per batch.

Shader-visible slots referenced by a queued dispatch are protected
until the corresponding observed host fence wait. Writes and descriptor
copies to those slots reject; CPU-only RTV snapshots remain mutable.
The offline lowerer proves wait ordering; actual wait is executed by
Vulkan during replay, not an assertion of a live guest callback.
Whole-stream errors reject before GPU selection. Single-device and
single-queue limitations remain; no bundle inheritance, enhanced
barriers, live resource release or arbitrary root signature ABI yet.
