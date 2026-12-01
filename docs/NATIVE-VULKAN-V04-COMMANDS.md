# V04 command translation: first complete implementation pass

## Scope and provenance

The approved V04 scope is command recording, descriptors, copies, barriers,
fences and dispatch. Reviewed pinned Leonida docs/d3d12_vulkan.md (record
versus execute semantics, allocator lifetime, command IR), runtime source
and the existing TuxBox reference; no upstream code is vendored. All new
code is independent Rust, GPL-3.0-only. Preserve earlier accepted hardware
receipts and existing D3D12 reference. This pass is a bounded working
single-device, single-queue implementation over the existing executor,
not an assertion of complete title ABI coverage.

## Transport v1

Little-endian dwords: 0x5748434c, version 1, record count; at most 512
eight-dword events, unused words must be zero. All IDs are typed per
object category and belong to this stream's one device. Offsets/sizes
are bytes; 4-byte alignment, aggregate backing/read/upload budgets and
256 lowered records are enforced by the existing wire decoder. No
host pointers, no proprietary inputs. Allocation topology is frozen after
the first execution. All readbacks are terminal diagnostic operations.

| Opcode | Parameters after opcode |
| --- | --- |
| 1 | resource, bytes |
| 2 | alias, parent, offset, bytes |
| 3 | allocator |
| 4 | list, allocator |
| 5 | descriptor heap, kind (1 GPU UAV / 2 CPU RTV), slot count |
| 6 | pipeline, kind (1 scalar / 2 translated32 / 3 translated64 / 4 solid), scalar machine words |
| 7 | heap, slot, resource, offset, bytes, width, height (GPU width/height zero) |
| 8 | fence |
| 9 | list, root signature subset (1 compute / 2 graphics) |
| 10 | list, pipeline |
| 11 | list, GPU descriptor heap |
| 12 | list, descriptor slot |
| 13 | list, CPU RTV heap, slot |
| 14 | list, packed RGBA root constant |
| 20 | list, resource, before state, after state |
| 21 | list, UAV resource |
| 22 | list, old alias, new alias |
| 23 | list, resource, offset, bytes, fill value |
| 24 | list, source, source offset, destination, destination offset, bytes |
| 25 | list, groups X, groups Y=1, groups Z=1 |
| 26 | list (solid draw) |
| 27 | list, resource, offset, bytes, upload seed |
| 28 | list, source, source offset, destination, destination offset, bytes, delta |
| 30 | close list |
| 31 | execute closed list |
| 32 | signal fence, value low/high |
| 33 | wait on prior same-queue signal, value low/high |
| 34 | host wait on latest submitted signal, value low/high |
| 35 | reset allocator |
| 36 | reset list, allocator |
| 40 | read resource, offset, bytes |

## Semantics

- Separate open/closed lists, allocator ownership/generations, no reset
  of in-flight allocator/list, no stale closed-list execution after reset.
  Fresh command state on reset; record-time pipeline/root constants.
- GPU UAV descriptor slot captured by identity and resolved at execute;
  CPU RTV copied at record time. Heap changes clear bound root table.
  GPU descriptor sets used by Vulkan remain immutable per dispatch.
- Exact supported legacy state values: COMMON=0, RTV=4, UAV=8, non-pixel
  SRV=64, COPY_DST=1024, COPY_SRC=2048. Explicit transitions only.
  Reject incorrect before-state, redundant transitions, missing UAV
  state, out-of-bounds operations and overlapping active aliases.
- Alias barrier requires overlapping ranges of the same backing,
  active old alias, both COMMON. Reuses bytes in the known buffer subset;
  not general image alias preservation. Conservative global Vulkan
  synchronization2 covers memory dependencies, not yet optimized masks.
- Fill, upload, buffer copy, physical-address add, scalar fixture compute,
  binary-origin translated wave32/wave64 compute and solid raster draw
  all lower to actual native Vulkan work. Each closed-list execution
  forms a VkCommandBuffer batch, sharing backing and pipelines.
- Guest fence values are 64-bit monotonic, mapped to queued batch serials.
  A prior same-queue wait uses the chained Vulkan timeline dependency;
  host wait on latest pending batch emits a real host timeline wait.
  All work is lowered before execution. This is not a live guest fence
  callback or a separate Vulkan semaphore per guest fence object.
- Actual translated dispatch uses the qualified full 144-byte ABI
  against a bounded backing-relative address, with the original float
  requirements. Both waves run in the mixed command stream on NVIDIA.

## Qualification

test_command_gpu.py independently constructs a mixed two-batch workload
and an exact expected lowered byte stream. It tests changed GPU/CPU
descriptor slots, pipeline/root constant capture, resource transitions,
alias handoff, upload/copy/dispatch/draw, 64-bit fence values, host wait,
allocator/list reset, four readbacks. Thirteen mutations must reject
before GPU selection. Actual output bytes are compared by the native
executor against the CPU oracle. Lavapipe executes the scalar variant;
NVIDIA executes actual binary-origin full-ABI translated waves. The
combined hardware script builds once, tests V03D sampler, V03E binary
split ABI, and V04 mixed replay (both full-ABI waves). No repeated V02
standalone hardware tests, no title launch.

## Explicit remaining limitations

V03: general title shader container extraction, graphics-stage ABI,
all RDNA2 instructions, full T#/S#/V# decoding, typed/UAV/atomic image
coverage, persistent production PSO cache and general guest VA.
V04: real COM entrypoints (V06), general root signature packing, all
command/list types, bundle inheritance, enhanced/split barriers,
resource lifetime across live submissions, asynchronous queues/events,
indirect execution, predication, queries, arbitrary pipelines,
texture copies and presentation. V05 owns broad graphics state and
mesh/indirect rendering. Unsupported behavior is rejected, not faked.
V02F actual XMem and virtual resource placement remains open. V04
implementation pass is not its final production exit gate. No roadmap
change, no title readiness/FPS assertion.
