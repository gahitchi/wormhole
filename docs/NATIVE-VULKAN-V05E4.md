# V05E4 recorded vertex fetch

Pipeline kind 9 and event 51: list,image,mip,layer,vertex-buffer handle,
byte offset, packed RGBA endpoints. Wire 31: same without list plus
reserved zero. VERTEX state 1, 48-byte bounded span (three vec4 float
vertices), 4-byte alignment. Real vertex fetch from device-local backing,
not an embedded triangle in the GPU backend. All pooled buffers have
vertex usage in this foundation. Synthetic ISG1 container register 0,
float4, passed to pinned translator with RDNA2 fetch-call instruction
and pos0 export v4..v7; existing binary PS exports SGPR color. Reflection
requires exactly location 0 vec4f input. Native binding stride 16,
three vertices, full viewport/scissor. Independent CPU triangle coverage
oracle accepts small integer clip XY, z0 w1, nondegenerate triangle,
rejects pixel-center edge ties. Not a general guest vertex input layout,
clipping reference, indexed guest draw or title PSO. CI gate to follow.
