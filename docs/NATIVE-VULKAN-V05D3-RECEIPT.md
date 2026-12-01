# V05D3 accepted receipt

Revision 5a197c6f6f9b3805c717d906a58e4873600f6f6e.
Laptop receipts /home/blob/wormhole-native-v05d3.EPuxO5Sj.
RTX 4050 10de:28e1, Vulkan 1.4.357. Upstream tests 17 passed,
one benchmark ignored; adapter tests 2 passed. CI 46635730619
and compiler 46635605219 succeeded. Three images, five subresources,
13 detile regions (10+1+2), 32 commands, two queue submits,
192 checked bytes, 13508 logical bytes, 37440 explicit allocated
bytes, no pipelines, elapsed 1787021 ns, seven negative controls,
zero validation errors. Wire SHA256:
673b9afbfa10fe57f49d70b0e6afdea18b9cd0683f70642e032050865b3c0719.
Accept narrow linear/4 KiB color layout gate; no repeat needed.
No claim of title performance or all XG addressing.

V05D4 begins configured graphics state over persistent targets.
Pipeline kind 7 takes state in c: low four bits RGBA write mask
(nonzero), bit 4 additive RGB (saturating UNORM), alpha replacement.
Event 49: list, image, mip, layer, packed RGBA, packed XY, packed WH.
Two unsigned 16-bit components per packed coordinate, checked against
selected mip extent. Captures pipeline state at recording time.
Wire 29: image,mip,layer,RGBA,XY,WH,state. Initialized color layout
required. Dynamic scissor, full viewport, real blend/write mask PSOs,
reused per unique state; target view cached across submissions.
CPU oracle preserves masked components and outside rectangle.
Independent fullscreen GLSL, not general vertex/PSO/DSV ABI.
No title integration or broader depth/stencil/mesh claim.
