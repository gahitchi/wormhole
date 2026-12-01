# V05E1 translated vertex/pixel foundation

V05D4 CI 46636714593 and 46636583811 passed; NVIDIA pending.
New synthetic binary-origin graphics pair, sourced from independent ISA
listings, pinned Leonida decoder and translator, actual SPIR-V validation.
VS computes a fullscreen triangle from VertexIndex minus BaseVertex;
integer operations construct exact IEEE endpoint bit patterns. PS exports
s0..s3 (guest push constants) to MRT0. No interpolants, descriptors or
subgroup operations. Reviewed translator declares DrawParameters for VS;
enable Vulkan11 shaderDrawParameters only for this path. Split 128-byte
push ABI without tail because no heap/code address is accessed.
Strict full float controls on hardware; separate software endpoint-only
profile omits those modes, not a general floating-point equivalence claim.

Native wire 30: image/mip/layer, packed RGBA (each byte 0 or 255),
packed XY and WH rectangle, reserved zero. Command pipeline kind 8 and
event 50 with list prepended. Initialized persistent RGBA8 target,
explicit color state, real translated vertex and fragment modules,
one reused pipeline, cached target view, 128-byte guest constants.
No title shader, vertex fetch, general stage linking, interpolants,
descriptor resources, geometry or mesh support yet. Both CI and hardware
must establish actual execution. 
