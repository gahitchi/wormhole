# MVP Step 3D — native window and presentation lifecycle

## Input qualification

Step 3C exact revision 765ea40448311be1b51edf4fbe482e2814037142
passed Fast CI 46747973364. Both portable and PE jobs passed, including
production-name static loader imports, combined-profile staged XMem
transfers and explicit capacity pressure/reclamation. Reuse those
receipts; do not infer full translated shader-to-XMem dataflow acceptance.

## Native window lifecycle

The old presenter was fixed to the first RGBA8 source extent and rejected
all later extent changes. The explicit WORMHOLE_NATIVE_DYNAMIC_PRESENT=1
mode keeps one host-owned X11/Xwayland window and surface alive, tracks
source extent separately from actual drawable extent, and uses the
surface capability extent (or XGetGeometry when variable). Source
resolution changes request a window resize; external resize changes
only the destination extent. Blits use the actual destination extent.

Swapchain generations retire synchronization objects and images after
the device is idle. New generations reset per-image layout tracking,
not the successful frame counter. Acquire OUT_OF_DATE retries once
with a new chain; successful SUBOPTIMAL acquisition consumes the acquire
semaphore normally and schedules rebuild. Present OUT_OF_DATE does not
count a successful frame; the caller drains and retries once. Repeated
failure remains explicit. The existing coarse idle model is retained for
MVP correctness, not a frame-pacing optimization.

Register WM_DELETE_WINDOW on the owned native window. Observe it at the
next presentation call; drain, retire the chain and unmap the window.
Subsequent presentations fail the existing bounded ABI with E_INVALIDARG,
without poisoning the device or preventing normal resource destruction.
This is a local close policy, not a claim about a new Xbox HRESULT
contract. The fixed baseline remains selectable and retains fixed-extent
rejection.

The integrated synthetic launcher accepts --dynamic-present and records
the actual mode in its receipt. No new Xbox methods, HWND mapping, title
launch, Wine graphics fallback, fullscreen/HDR or minimized-window
suspension support is inferred. The host-owned window is not yet a
title-owned Win32 window. The present path still accepts only the
reviewed one-plane RGBA8 COPY_SOURCE contract with null parameter record.
Real title ownership, additional formats and input/window events need
runtime evidence. Surface loss or external destruction remains fail-closed.

## Hosted targeted qualification

A dedicated CI workflow builds the exact native host and provider and
uses the existing signed 1.4.309 WSI validation layer with synchronization
negative control. The original two-frame fixture runs as an affected
regression. A four-frame extension drives source extents 64x64, 96x48,
96x48, 32x64. An external test process uses the exact logged native XID
on an isolated Xvfb display, resizes the window to 80x72 before frame 3,
and sends WM_DELETE_WINDOW after frame 4. Assert exactly one window,
four swapchain generations with expected extents, four accepted
presentations, two rejected post-close presentations, successful
normal teardown, and zero validation errors. The test does not capture
the displayed framebuffer and does not inject driver OUT_OF_DATE
or SUBOPTIMAL results. No compiler acquisition or proprietary inputs.

No new lifecycle receipt has passed at implementation time.
The branch is stacked on the qualified capacity revision to preserve
prior evidence. Next: private launch orchestration and consolidated
qualification, with title initialization still a separate gate.
