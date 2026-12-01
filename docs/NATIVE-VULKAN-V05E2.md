# V05E2 linked vertex/fragment interface

V05E1 compiler workflow 46639112532 passed strict and software binary
translation, actual Lavapipe rendering, 80 checked bytes, 13 commands,
two submissions, one pipeline, elapsed 25723055 ns, validation errors 0,
five invalid input controls and incorrect translated PS rejected.
Strict hardware execution still pending.

V05E2 extends this with real RDNA2 exp param0 and v_interp_mov_f32
instructions. Vertex 0 exports original guest SGPR color, vertices
1/2 flip red/green respectively. PS reads all four components via flat
attribute 0, not SGPR color. First provoking vertex must match prior
CPU oracle despite other vertex values differing. Native reflection
checks location decorations, variable storage class, pointer type and
vec4<f32> type; VS output and PS input locations must match, PS inputs
flat, PS output location 0. No user vertex attributes. Reject valid
modules with an unmatched location before creating graphics pipeline.
CI compiles strict and software endpoint profiles, executes both
software pairs. Hardware combined script adds linked strict pair.
No general varying interpolation, descriptor linking, vertex fetch,
title shader extraction or mesh support yet. No title claim.
