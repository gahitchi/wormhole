# V05E5 translated graphics resource binding

Pipeline kind 10, c mode 0/1/2, d zero. Event 52 list, source image/mip/layer,
destination image/mip/layer. Wire 32 adds mode at final word. Initialized
RGBA8 source in sampled layout, distinct destination in color layout.
Actual RDNA2 explicit-LOD sample, binary translated VS/PS, 128-byte SGPR
push constants. Source descriptors use one immutable set per subresource,
two sampled image entries (fallback blue, real source), two samplers
(fallback edge, registered white border), one shared serialized FNV table.
Mode 0 uses registered image, missing sampler (edge); mode 1 registered
white border; mode 2 missing image and sampler (blue). Coordinates -1,0,
CPU oracle chooses first pixel, white, or blue. Source view and target view
reused across replay. Actual VkDescriptorSet set0 binding0/1/2, runtime
array/dynamic indexing negotiated; reject other graphics descriptor
capabilities. Synthetic descriptor keys, not arbitrary title T#/S# decode.
Strict compiler CI; physical feature-dependent execution pending.
One extra small fallback image and coherent table allocation reserved.
No general texture coordinate/lod/sampler state or title graphics ABI claim.
