# V06C — Persistent buffer ownership

The session owns a reusable command pool and coherent Vulkan buffers.
Create zero-initializes real memory; write/read map coherent memory;
fill and copy submit actual GPU commands and wait on the same timeline
as the batch executor. Explicit memory dependencies protect host/transfer
visibility. Resource destruction is synchronous; IDs are never reused
within a session. Backend/validation errors poison the context.
The C fixture checks actual retained bytes after separate GPU calls,
zero initialization, allocation cap, out-of-bounds/overlap rejection,
stale IDs and unchanged output on rejected reads.

This is a bounded coherent-transfer subset. No persistent images,
descriptor sets, GPU-local staging, guest VA, root signatures or PSO
objects across independent V04 batches are claimed. VkPipelineCache is
persistent but pipeline objects remain batch-local. The initial limits
are not a complete device-wide budgeting policy. Hosted CI pending.
