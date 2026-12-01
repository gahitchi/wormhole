# V05D5 persistent configurable D32 depth

Format 4 D32_SFLOAT, state 5 depth attachment; same checked pitched
transfer footprints with DEPTH aspect and dedicated native allocation.
Depth sampling, XG depth swizzle, color attachment use reject.
Wire 34 color ID/depth ID/RGBA/z float bits/XY/WH/depth state.
Event 54 prepends list and omits state; pipeline kind 12 captures state.
Both selected mip0/layer0 initialized in matching color/depth layouts
and same extent. Normalized finite z, compare ops 0..7 Vulkan values,
bit 3 depth write enable. Pipeline variants and views reused across
submissions, real depth attachment LOAD/STORE. CPU oracle compares
depth and writes depth/color independently per pixel. Depth readback
is raw D32 float bits with guard preservation. Native independent
GLSL VS/PS (translated graphics depth export remains open). No stencil,
MSAA, arbitrary DSV formats, general subresource binding or title claim.
