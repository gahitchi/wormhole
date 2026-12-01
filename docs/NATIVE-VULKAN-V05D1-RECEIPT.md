# Accepted V05D1 receipt and V05D2 compressed image boundary

User output at 80b6bc92fbd13f934224c6e2236b8779267dab85,
receipt /home/blob/wormhole-native-v05d1.NXzzybTw, RTX 4050 10de:28e1.
CI 46633736857 passed, preceding compiler CI 46633601934 passed.
17 commands, two batches, 128 checked bytes, 272 logical bytes, 1536
explicit allocated bytes, one pipeline, elapsed 3747996 ns.
BGRA8 sampling, padded rows, six rejected invalid inputs and shader
mutation rejection. Zero Vulkan validation errors. Accept this gate.

V05D2 adds wire format 2 BC1 RGBA UNORM and 3 BC3 UNORM. Actual Vulkan
optimal-tiled compressed images; textureCompressionBC negotiated only
when required. Format capabilities checked using existing image query.
Block-aware footprints use ceil(width/4), ceil(height/4), 8 or 16 bytes
per block. Buffer offsets and pitches must align to block byte size.
Vulkan bufferRowLength is expressed in texels, not blocks. Edge mips
smaller than a block are supported by full-subresource copies.
CPU oracle independently decodes BC color and alpha palettes; exact
endpoint fixtures avoid implementation-specific interpolation rounding.
No CPU expansion of uploaded compressed texture data on GPU path.
Compressed render targets reject; no BC2/4/5/6/7 or XG swizzle yet.
No claim of arbitrary compressed texture oracle exactness or title
compatibility until applicable cases are verified.
