# V05D1 native format and row-pitch qualification

The independent event stream uploads a BGRA8 image with two 16-byte
pixel rows separated by 8 padding bytes. A separate RGBA8 target is
initialized. The second queue batch samples the BGRA8 source into RGBA8,
then reads both original and converted images with padded row pitch.
All 128 output bytes (including untouched guards and row padding) are
compared. Six malformed operations reject before device creation;
a shader that erroneously swaps red/blue must fail the output oracle.
The tested format identities and pitches are native wire values, not
Xbox XG swizzle modes or D3D12 enum values. No title claim.
