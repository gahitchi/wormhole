# V06S — Native X11 WSI / Xbox PresentX subset

Opt-in WORMHOLE_NATIVE_PRESENT=1 enables instance surface/Xlib and
device swapchain extensions for persistent sessions. Native host
dynamically loads libX11, owns a fixed-size X11 window, validates
surface support/usage/format/extent, creates a FIFO swapchain and
acquires actual swapchain images. It blits a persistent RGBA8 image
on Vulkan, transitions it to PRESENT_SRC_KHR, and calls
vkQueuePresentKHR. Acquired-image layouts and fence lifetime are
tracked; the synchronous path waits for completion. No CPU bitmap
presentation or Windows D3D12/DXGI calls.

Queue slot 30 single-plane legacy PresentX prefix reviewed against
TuxBox 6e2c5dab406139014ed3f710151de023519c4265 commands.rs and
commands/present.rs. Supports only one full RGBA8 source in COPY_SOURCE,
null parameters, fixed extent, no overlays or frame event emulation.
Unsupported requests reject. The independent PE fixture submits two
frames through actual PresentX on Xvfb with strict Vulkan validation;
host receipt checks both token markers. A successful vkQueuePresentKHR
is not proof of actual game display or hardware timing.
No native Wayland surface, resize, close/event pumping, multiframe
pacing, HDR, plane composition or actual title-window/input integration.
Hosted qualification pending.
