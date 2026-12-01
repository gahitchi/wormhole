# V05E6 native mesh execution

New pipeline kind 11, event 53 list/image/mip/layer/packed RGBA/XY/WH,
wire 33 same without list and reserved zero. Persistent color image,
endpoint color and bounded scissor. Actual VK_EXT_mesh_shader only:
device extension and feature negotiation, explicit local size/output
count validation and Vulkan device limit checks. No hidden vertex
fallback. Pipeline uses MeshEXT + fragment, no input assembly or
vertex input state, draw via vkCmdDrawMeshTasksEXT(1,1,1).
Synthetic RDNA2 wave64 NGG mesh fixture, generated PSV0 64x1x1,
max 3 vertices/1 primitive, m0 alloc request and pos/prim export.
Pinned wave64 emulation, strict float modes, push constants 128.
No task shaders, general dispatch dimensions, arbitrary mesh output
or guest mesh/PSO binding. Compiler CI and hardware gates separate.

Correction: wave64 scheduler workgroup array is 141 dwords (564 bytes),
plus 4-byte mesh counts = 568 bytes. Initial metadata guard was too low;
corrected compiler and native reflection require the actual allocation.
