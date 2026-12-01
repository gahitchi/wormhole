# V05D2 compressed image gate

Five persistent images across two native submissions. BC1 RGBA 7x5
with padded block rows and a 3x2 mip, BC3 4x4 with alternating alpha
endpoints, three RGBA8 targets. Independent synthetic blocks use exact
RGB565 endpoints and BC1 transparent selector. All raw compressed
readbacks and sampled pixel bytes, including output padding, are
checked against the CPU oracle. Six malformed inputs must reject
before Vulkan selection. Native feature negotiation is mandatory.
The test uses the bounded native wire, not real Xbox XG layouts.
Hardware/CI evidence pending at publication.
