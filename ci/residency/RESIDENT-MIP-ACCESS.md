# 0014 — Resolve only held mip source pages

The previous Texture::changed resolves the full guest mip chain before reading only the mips selected by Residency::first(). This can unnecessarily acquire or touch backing for omitted larger mips, and can cause a refused full-span acquisition to fall back to per-mip reads even when the needed suffix is accessible.

0014 takes one residency snapshot before resolution and uses that same index for the read loop. The guest source span bounds only the already-selected suffix; full-range write-watch and profiling spans are preserved. No new mip omissions, eviction, quality reduction, render heap release, descriptor narrowing, or waits. Growth still expands the next acquisition and is covered by the existing note on native mapping. The old full-range calculation is replaced with an equivalent single-pass fold.

Host CI executes the actual span helper with empty, nonmonotone and randomized ranges, plus a synthetic 35k-texture page-request model. The latter counts requested 64 KiB-aligned bytes, not physical RAM or distinct pages. Windows typecheck covers the strict ignored RTX 4050 fixture, which uses native reserved-image mip mapping, fake XMem request capture, exact snapshot bytes, and later full-chain growth. The fixture does not test pixel output or a real XMem backing allocation. Keep 0013A disabled pending late-descriptor synchronization proof.

Render-heap retention must respect guest range ownership, even when wrapper reference counts drop. No speculative release of committed render heaps is made here. After the new fixture passes, investigate real XMem backing acquisition costs and render-heap ownership using focused measurements.
