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
