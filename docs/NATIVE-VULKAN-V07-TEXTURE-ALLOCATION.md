# V07 texture allocation candidate

## Reported title checkpoint

2026-12-02: Codex reports two physical RTX launches reached frame 0, passed
shared fence and raw buffer view setup, then stopped at XboxDevice11 slot 25
for a 3840 × 2160 RGBA8 texture, breakpoint 0x344196. Local commit aa1a4d6
was not available from GitHub. No raw descriptor or allocation result was
provided, so this is a candidate correction against the published provider,
not a verified root cause in the local retail-compatible implementation.

## Changes

- Allow default or explicitly requested 64 KiB alignment for the supported
  single-layer, single-mip, non-MSAA optimal color texture profile, including
  committed and placed creation.
- Requirements query no longer depends on placed-heap enablement or the
  small allocation smoke profile. Native VkImage requirements are obtained
  for an unbound temporary image; actual creation retains dimension,
  resource, logical and physical budget guards.
- Reject zero/undersized/misaligned extents and arithmetic overflow; aggregate
  native requirements without fabricating a texel-size-only answer.
- Report exact descriptor fields and rejection reason; success logging is
  opt-in with WORMHOLE_NATIVE_ALLOCATION_TRACE=1.
- Focused Wine/Vulkan test for 3840 × 2160 DXGI_FORMAT_R8G8B8A8_UNORM,
  default/explicit 64 KiB alignment, paired aggregate, invalid descriptors,
  no-budget metadata query and rejected actual creation, then real
  committed/placed creation in an explicit 256 MiB budget.

Do not bypass unsupported Xbox tile layouts, mip arrays, storage or MSAA
formats by guessing size. Dedicated allocation requirements and native
placement compatibility remain checked at creation. Unknown retail ABI
records and actual physical requirements must be reconciled with aa1a4d6
before a new title launch. Keep experimental async flags disabled for the
first retail repro. Hosted lavapipe qualification does not prove title
compatibility or RTX execution.

## Full-resolution render-target follow-up

For the same bounded color profile, admit explicitly requested COMMON
initial state and explicit transitions between COMMON and the existing
copy/render states. Guest COMMON is not evidence that native image content
has been initialized: host layout and initialization checks are unchanged.
An explicit typed Texture2D RTV for mip 0/plane 0 maps to the existing
native view; format reinterpretation and other subresources remain rejected.
The placed 4K fixture now starts in COMMON, transitions to RENDER_TARGET,
clears to magenta using real dynamic rendering, transitions to COPY_SOURCE,
copies to a padded readback buffer, restores COMMON, checks fence completion
and compares all 8,294,400 pixels. No implicit state promotion, texture SRV,
UAV, additional mips, depth/stencil or retail ABI is claimed.

## Usage-aware 4K image requirements and binding

The previous wire format discarded resource flags, so a valid shader-only
or combined render/storage allocation could be rejected or queried using
the wrong Vulkan usage. Extended opcodes 20/53/56 records carry the supported
D3D12 color, unordered-access and deny-SRV bits. The host checks both format
features and the exact Vulkan image-format properties before creation, then
uses the same create info for requirements and allocation. Legacy packet
lengths retain their previous color-only usage. Native replay also rejects
clear/draw on images without COLOR_ATTACHMENT usage.

The fixture checks four additional 4K RGBA8 usage combinations, committed
and placed allocation for each, and a real second full-resolution clear and
readback on the combined render/storage texture. Texture SRV/UAV execution,
shader layouts, typeless reinterpretation, depth and additional subresources
are still not admitted. No retail descriptor flags are inferred; this is a
candidate for a plausible allocation-path limitation, not a confirmed fix
for aa1a4d6. Matching PE and host binaries are required for new wire records.
