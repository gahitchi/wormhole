# V03C receipt and V03D sampler integration

User output at 184421fcbaca898310c4b92991fc36debe91efde: pinned image
compiler passed, NVIDIA RTX 4050 (10de:28e1) executed 3 image dispatches,
two hits (one hash collision), one miss; 1024 bytes including guard words
matched; validation_errors=0. Descriptor snapshot 16 slots, 644 bytes,
device local. Both workflows 46624730855 and 46624730919 succeeded.

V03D extends the same ABI with separate image and sampler bounds in a
shared immutable map. Sampler keys are padded as specified by the reviewed
compiler. A real translated image_sample_lz reads the same R32_FLOAT image
at an out-of-range normalized coordinate using two registered point
border samplers (white and black) and an unregistered key selecting the
clamp-edge fallback. Expected values 1, 0, 2. Three descriptors per array,
all populated. Source-grounded GFX10 S# bits; actual general sampler
decoding, comparison/anisotropy, typed storage and root signatures remain
future work. No new claim of hardware success until tested.
