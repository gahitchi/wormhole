# Retail indirect graphics execution

The native guest provider's retail list slot 61 now routes single-action
DRAW, DRAW_INDEXED and DISPATCH command signatures. Graphics recording
captures the existing typed input/descriptor/pipeline/attachment snapshot.
The argument and optional count resource are retained until submission.
The argument range and INDIRECT_ARGUMENT state are checked at execution.

The ordered executor flushes preceding segments before invoking native
RPC opcode 128. Its 40-byte indirect header carries argument resource,
offset, count resource, count offset, maximum count and stride. The
remaining packet is the existing opcode 110 graphics snapshot. The
host reads live GPU-written argument and count buffers, clamps the count,
decodes the signed indexed base vertex and ignores zero-work commands.
It validates numeric records before any draw and uses the existing
validated Vulkan draw path for each active record.

Bounds: 64 records per call, 4096-byte stride; the final record only
requires its actual command bytes. The current fallback is synchronous,
not Vulkan GPU-side indirect execution. Resource and index/view validation
still occurs in each draw; a later resource-validation failure can leave
an earlier draw executed. Raw observation graphics, external/addressed
argument buffers, root-mutating signatures, mesh and ray dispatch are
not admitted by this path. No gameplay or performance qualification is
claimed.

The general raster RPC control checks actual indexed and nonindexed
rendered pixels, GPU-copied argument/count data, stride, count clamp,
zero count and rejection of an invalid numeric record without drawing
a valid prefix. Unit controls cover decoding and overflow. CI must pass
before this branch is a qualified candidate.
