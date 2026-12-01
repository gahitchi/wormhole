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

## Validator differential

Foundation 46670086638 reproduced the same PRESENT_AFTER_WRITE diagnostic
with VVL 1.3.275 despite acquire and render-finished semaphore handoff.
KhronosGroup/Vulkan-ValidationLayers issue #7479 identifies an equivalent
ALL_COMMANDS/layout-transition diagnostic, fixed by #7480 in February
2024, after 1.3.275. This is a plausible tool-version issue, not proof
that our WSI implementation is correct. The WSI gate now uses only an
isolated signed LunarG 1.4.309 validation-layer package; the loader,
Lavapipe ICD, WSI code and strict error handling are unchanged. It logs
the actual enumerated layer version, requires an independently recorded
WAW hazard to be detected without executing the invalid command buffer,
and requires the unmodified PE presentation test to pass without errors.
No message filtering, validation disablement or blanket exemption.
V06T runs independently even if the presentation gate fails.

## Hosted result

At a5c0b58, Foundation 46679465144 Wine bridge passed. Enumerated VVL 1.4.309,
independent overlapping-write hazard detected without submission; real swapchain
with three images and both frame tokens 11 and 12 successfully presented;
no validation errors. The WSI implementation was unchanged from the failing
old-layer run. The old diagnostic is therefore resolved in the hosted profile.
This does not qualify hardware presentation, Wayland windowing or resize.
