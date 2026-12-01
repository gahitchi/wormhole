# V03E binary shader ingestion and compiler identity

Independent fixtures assembled with LLVM gfx1030 machine encodings for
wave32 and wave64, then decoded with pinned Leonida rdna2_decode.py.
Exact decoded encoding coverage is checked, so unknown words cannot
silently disappear. The resulting disassembly feeds the pinned translator;
both push-constant variants retain the existing ABI and oracle. CI
compiles and validates, physical GPU execution of the binary-origin
modules is a separate gate.

compile_rdna2.py accepts a bounded raw compute program plus explicit
wave, thread count and USER_SGPR metadata. This is a compilation-only
entry point, not yet FSSM/FSPX parsing of the actual title container.
It exports the exact reviewed upstream tree, decodes all instruction
bytes, checks emitted metadata and validates the module. A successful
package is atomically published, keyed on code identity, stage/profile,
ABI, metadata, compiler pin/tree, Python and SPIR-V validator versions.
An existing matching package is revalidated and reused. Different keys
or modified module bytes are rejected; never silently use stale output.
No proprietary data goes into CI. No general graphics-stage ingestion,
fully decoded ISA coverage, or production pipeline cache performance
claim is made. V04 will link bounded translated compute to list replay.
