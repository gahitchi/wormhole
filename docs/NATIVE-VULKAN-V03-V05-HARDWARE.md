# Accepted combined hardware receipt

User-supplied qualification.log at 8ff5de6d8d65c6b69c041e19fdaa901400e5d336.
Receipts /home/blob/wormhole-v03-v04.2TM4Dsvw.
RTX 4050 Laptop GPU 10de:28e1, Vulkan 1.4.357, physical subgroup 32.
Foundation CI 46628116728 and compiler CI 46628116460 successful.

V03D: 2 registered samplers, fallback clamp-edge, 1024 checked bytes.
V03E: two independently assembled RDNA2 binaries, four translations,
two split-ABI modules executed and two full-ABI modules in V04.
V04: two actual submits, 23 commands, six pipelines, 1024 checked bytes,
3072 explicit allocated bytes, elapsed 5405269 ns, 13 negative controls.
V04D/V05A: grouped lists, split barrier, descriptor copy, indexed and
indirect rasterization, depth, blending, scissor, two submits, 13 commands,
416 checked bytes, 2208 explicit allocated bytes, elapsed 11816669 ns,
10 negative controls and incorrect depth shader rejected.
Zero reported validation errors in all workloads. Both final markers pass.
Accept these narrow gates; no title execution or FPS claim.

V05B adds persistent RGBA8 optimal-tiled images across batches of one
recorded replay. Explicit per-mip/layer layout and initialization checks,
buffer-image upload/read, image-image copy, graphics load/store and partial
draw. Image and buffer logical bytes share 16 MiB cap; physical allocations
use existing per-heap/total caps. No compressed/XG layout, sampling from
persistent images, actual guest RTV descriptor ABI, cross-replay lifetime,
or title integration claimed.
