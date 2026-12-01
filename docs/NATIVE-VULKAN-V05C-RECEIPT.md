# V05C accepted hardware receipt and V05D1 format/row-pitch extension

User output at 533c64312f1a2bbb956d61017da5294849738042, receipt
/home/blob/wormhole-native-v05c.ZlgHMHXN. RTX 4050 10de:28e1.
CI 46633144176 successful; predecessor compiler CI 46633019126 successful.
23 commands, two queue submissions, 192 checked bytes, 592 logical bytes,
5888 explicit allocated bytes, two pipelines, elapsed 13807777 ns.
Two sample draws reuse one descriptor set, one source view and one sampler;
two target views. Six invalid operations and wrong shader rejected.
Zero validation errors. Accept V05C narrow scope; no FPS/title claim.

V05D1 preserves existing wire values and extends image declaration
wire 5 / event 41: format field after layers, 0 RGBA8, 1 BGRA8 UNORM.
BGRA8 is a transfer/sample source, not a render target in this subset.
Real VkFormat B8G8R8A8_UNORM image and view perform component conversion
when sampled into RGBA8. Copy requires equal extent and format.
Wire 23/25 and events 43/45 accept row pitch in bytes as the final
nonreserved field; zero tightly packed. Pitch must be >= row size and
multiple of four, checked footprint=(height-1)*pitch+width*4, bounded.
Native VkBufferImageCopy uses bufferRowLength in texels, not bytes.
CPU oracle copies only pixel bytes per row and preserves padding on
readback; samples convert BGRA bytes to logical RGBA. No arbitrary
texture tiling or compressed-format support. Explicit sampled usage
also covers transitions to sampled state even if not sampled in replay.
