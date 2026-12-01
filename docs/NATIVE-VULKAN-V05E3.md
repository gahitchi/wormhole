# V05E3 smooth graphics interpolation

V05E2 CI 46639735062 and 46639735134 passed. Hardware remains queued.
V05E3 adds pipeline kind 8 mode c=1 and wire 30 final word 1 for
smooth fixture; previous zero ABI unchanged. RDNA2 VS exports distinct
float endpoint varyings, PS v_interp_p1/p2 reads untouched I/J registers.
Pixel-center red/green gradients computed by independent rational CPU
oracle; blue and alpha come from guest SGPR color. Power-of-two target
dimensions <=64 prevent near-rounding-tie issues. Strict and separate
software profiles, linked module type and interpolation decoration
checks. Independent wire, mismatch and wrong translated PS controls.
Native pipeline variants keyed by interpolation profile, separate module
names allow direct/flat and smooth profiles in one plan. No arbitrary
interpolation qualifier, perspective w variation or production shader
binding claim. No title input.
