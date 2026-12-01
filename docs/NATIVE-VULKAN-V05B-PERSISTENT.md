# V05B persistent texture/target replay contract

RGBA8 UNORM, optimal tiled 2D image arrays with bounded mip chains.
Allocation lifetime is the entire native replay (including multiple actual
Vulkan queue submissions), not one draw. Image memory uses dedicated
allocations within existing heap limits, not the buffer pool. Logical image
bytes participate in the combined 16 MiB budget. No actual title resource
allocation profile or XG layout is inferred.

Native wire op 5 declares image ID, width, height, mips, layers. Image IDs
use a separate namespace from buffer handles. Op 22 transitions one
subresource (image, mip, layer, before, after); state values 0 undefined,
1 transfer destination, 2 color attachment, 3 transfer source. Op 23 uploads
from a buffer (image, mip, layer, buffer, byte offset), op 24 draws with
load/store (image, mip, layer, packed RGBA, left-half flag), op 25 copies
to a buffer (same fields as upload); op 26 copies a full equal-size
subresource (source image/mip/layer, destination image/mip/layer).
Explicit transitions must match state and initialization; no discard or
implicit promotion. All transfers tightly packed, four-byte-aligned.
Image views select one mip/layer; draw pipeline reused across batches.

Command stream event 41 declares the image, 42–46 record corresponding
wire opcodes 22–26 with an additional command-list identity. Buffer states
are validated by command replay; image states by the ordered wire decoder.
Image draw requires the bounded solid pipeline and graphics root signature.
This is not yet a full guest image/RTV/SRV descriptor binding interface.

Fixture: two images, seven subresources allocated, three uploaded, two
draws with preserved pixels, one image copy, four image-to-buffer copies,
two submissions and one host wait, nine pre-device rejection controls.
Readback compares the CPU oracle and includes untouched buffer guards.
The unused mips remain undefined, never read. CI exercises staged mode.
NVIDIA uses device-only buffer backing. Sampling persistent textures,
compressed/tiled formats, depth persistence, cross-execution lifetime
and translated graphics shaders remain V05 work.
