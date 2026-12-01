# V06G — Persistent render target integration

The session now owns actual device-local RGBA8 VkImage and VkImageView
objects and memory, sharing the bounded resource budget. Clear uses native
dynamic rendering attachment load/store, not a CPU fill. Readback uses a
pitched VkCmdCopyImageToBuffer into a persistent buffer. Image layouts are
tracked across calls; undefined reads, invalid extents, nonfinite clear
colors and stale IDs reject before submission. The fixture verifies separate
clear/read submissions, six exact green pixels, preserved row padding and
actual timeline advancement. All objects are destroyed before the device.
No general image format, descriptor heap, guest PSO or swapchain claim.
This native layer is the prerequisite for actual Xbox RTV slots.
