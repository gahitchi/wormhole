# Accepted V05B hardware receipt

User-provided output at 2cda39986babe20613e45fadaf6b771efa6ac2e1.
RTX 4050 Laptop GPU 10de:28e1; Vulkan 1.4.357. Receipt directory:
 /home/blob/wormhole-native-v05b.jhYZuM1C
CI 46632480261 successful, including Lavapipe and Wine.
Two persistent images, seven allocated subresources, three uploads, two
draws, one image copy, four image readbacks, nine negative controls.
Two real Vulkan submissions, timeline 1->3, one host wait, 27 commands.
256 bytes checked, 816 logical bytes, 5760 explicit allocated bytes,
one graphics pipeline, elapsed 3944907 ns, zero validation errors.
Accept bounded replay lifetime; no game/FPS or cross-execution claim.

V05C extends this with state 4 (fragment sampled), wire 27
(source ID/mip/layer, destination ID/mip/layer), command event 47
(list then same fields), pipeline kind 6. Requires initialized source
in sampled layout and initialized destination in color layout, rejects
same-subresource feedback and scales other than 1x or 2x per dimension.
Actual fragment-stage sampling through nearest clamp-to-edge Vulkan
sampler. Single-subresource image views, immutable source descriptor
sets cached per subresource, destination views cached and retained
through all submits. Source images get SAMPLED usage only when needed.
The shader and CPU oracle operate on RGBA8. Not general Xbox format,
XG layout, mip filtering, bindless graphics ABI or title shader support.
