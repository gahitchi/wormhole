# V05C persistent render target sampling qualification

Source layer 1 of a 4x2 image is uploaded with nonuniform values, rendered
into on its left half, then transitioned to shader-read-only in batch 1.
Batch 2 samples it through an actual fragment shader and nearest sampler
into two initialized destination mip views (8x4 and 4x2), preserving one
immutable source descriptor across both draws. Two target views, one
sampler, one sampled pipeline and one solid pipeline. Readback includes
guard words. Independent expected lowering, CPU output comparison,
six pre-device rejection controls, one shader-output mutation.
This is RGBA8 nearest sampling using explicit LOD 0 in a single-mip view,
not general Xbox descriptor/format interpretation. No title claim.
