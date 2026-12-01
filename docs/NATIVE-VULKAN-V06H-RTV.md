# V06H — Xbox render-target path

Additional pinned TuxBox ABI facts: device/views/creation.rs RTV creation,
device.rs descriptor heap slots 8/9/10, commands.rs clear slot 52,
commands/barriers.rs slot 26 transition, commands/standard.rs slot 16
texture copy location. Source remains independent; reviewed signatures
match MinGW structs for these narrow operations.

Implemented Xbox base device RGBA8 default committed render target,
CPU RTV heap, direct queue/list, recorded full clear, explicit render
target to copy-source transition, pitched texture-to-readback copy.
Recorded clear retains the target even after descriptor heap destruction.
State transitions are validated against a shadow state at Execute; native
layouts are separately tracked. The independent PE fixture checks exact
magenta pixels, padding and persistence across two submissions.
No shaders, PSO, draw, sampled textures, swapchain, full descriptor or
extended device claim. The conservative implementation retains descriptor
resources, only supports null RTV descriptions, and uses synchronous
external synchronization. Hosted qualification pending.
