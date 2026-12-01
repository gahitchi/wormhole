# V05A: indexed raster, depth, indirect and blend foundation

First V05 implementation over V04 recorded graphics commands. Command
pipeline kind 5, event 29 records a bounded indexed-raster fixture,
capturing the CPU RTV descriptor and requiring graphics root and RTV
resource state. Wire opcode 21: destination handle/offset, even width,
height, remaining words zero. Output bounds and image/device limits
checked. This is not a general draw ABI.

The Vulkan backend uses real vertex and index buffers, one direct indexed
draw and two vkCmdDrawIndexedIndirect calls with an actual command
buffer argument, a D32_SFLOAT depth attachment, two graphics pipeline
variants (opaque/additive), dynamic viewport and scissor and native
dynamic rendering. The first draw writes blue with depth 0.5. Red at
0.75 must fail depth; green at 0.25 passes but only on the left half,
blending to cyan. Readback checks every RGBA8 pixel and surrounding
buffer guards. Both color and depth allocations and the 56-byte
geometry/indirect allocation count against the existing budgets.
Fixed independent GLSL fixtures, not translated title graphics shaders.
No persistent image resources, arbitrary vertex layouts, real guest
indirect arguments, texture copies, mesh shaders, stencil, MSAA or
presentation yet. These remain V05/V06 work. No title claim.
