# Retail indirect compute execution

Reviewed TuxBox reference 6e2c5dab406139014ed3f710151de023519c4265,
runtime/d3d12/src/commands.rs: ExecuteIndirect takes the signature, maximum
count, argument resource and offset, optional count resource and offset.
The retail list slot 61 is bound for single-action compute signatures,
including the existing Xbox 105 dispatch alias. The descriptor snapshot
and argument resources are retained through list copies and deferred execution.

At actual submission, the provider flushes the preceding ordered segment.
Opcode 127 receives five little-endian u64 fields (descriptor snapshot,
argument resource, byte offset, optional count resource, count offset) and
two u32 fields (maximum command count and stride). The host reads actual
buffer contents after previous GPU writes retire. Direct coherent buffers
use host reads; other admitted native buffers use checked staging copies.
The optional count is clamped to max count. Each 12-byte dispatch argument
is decoded with its signature stride; every group limit is validated before
dispatch, and zero-dimensional commands do not execute. Valid records use
the existing native typed compute engine and its descriptor/lifetime checks.

This is a synchronous, bounded execution fallback (64 commands, 4096-byte
stride), not vkCmdDispatchIndirect or GPU-side argument validation. It
preserves ordered GPU-produced input semantics but incurs readback and
submission boundaries. A rejected indirect record cannot execute a prefix
of that indirect batch; preceding ordered segments may already have run.
External/addressed guest buffers, graphics indirect draws, root mutation,
mesh and ray indirect signatures remain unsupported. The CI test uses GPU
copies to generate arguments and count, validates output bytes, zero count,
and all-record rejection. No gameplay or performance qualification claimed.
