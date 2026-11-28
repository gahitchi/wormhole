# TuxBox launcher integration candidate

Upstream: brcly/TuxBox commit 4907e11072230a2b6256c969dbd00b6180289df6, project_tuxbox/runtime_shaders.py, Git blob 3d927de8028f031018c8a7a59b060928b225ae37. The same source blob was observed on the default branch. The candidate modifies Apache-2.0 upstream code; retain upstream notices and the Apache license when integrating. The generator and synthetic tests are GPL-3.0-only.

Do not replace the launcher or its compatible cache protocol wholesale: existing source locks, HLSL content deduplication and compiler fingerprinting already work. This targeted candidate preserves them.

- Ordinary, stencil and wave32 requests with at most 64 KiB of input and no archive callback defer the temporary source copy until the initial cache miss. The source hash and stage are still checked. Warm hits avoid that write. Larger inputs, linked requests and archive paths retain their existing staging behavior. The maximum added input lifetime is 64 KiB per active worker; cold requests stage before waiting for a source lock.
- All successful shader/checksum publications take a separate destination-key lock after source/content processing. This serializes cooperating writers even when a stride retry changes the destination identity. It does not make the two-file format crash-atomic; readers still validate the checksum. Older launchers do not cooperate with this new lock. Avoid mixing versions writing the same cache.
- No modification to the actual local runtime is performed. The generator refuses any different source blob, outputs a new file, and never overwrites the original. Inspect the diff and port deliberately if the local revision differs.

CI fetches the exact upstream file, verifies its Git blob, generates the candidate and exercises the reviewed functions with synthetic data, real local file I/O and cooperating threads. External shader tools and format validation are stubbed. No GPU, actual shader, title or performance result is asserted.
