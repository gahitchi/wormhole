# V06L — XMem PE-side backing acquisition

Reviewed pinned TuxBox 6e2c5dab406139014ed3f710151de023519c4265
runtime/d3d12/src/device/heap/{backing,pages,virtual_place}.rs. The
exports are BOOL AcquirePhysicalBacking(address,bytes,backing,hold),
AcquirePhysicalBackingRuns(address,bytes,runs,count,hold) and void
ReleasePhysicalBacking(hold), prefixed TuxBox. The run is two u64
fields. A hold protects the backing's lifetime, not the current guest
mapping after invalidation. The page size is 64 KiB.

Independent PE helper dynamically resolves the real export names,
retains the DLL, rejects unknown/unbacked ranges (no raw address
fallback), supports contiguous and scattered backing, bounded retry,
exact coverage validation and release-on-failure. A projection maps
subranges into ordered pieces without transmitting host pointers.
The fake XMem DLL verifies only the acquisition ABI, lifetime,
invalid lengths/counts and cross-run projection under Wine.

**Not integrated into the provider.** A separate Linux native-host
cannot import a Wine process pointer as its own Vulkan host pointer.
A persistent guest-addressed resource needs a real shared backing
transport or explicitly synchronized staging and invalidation. Do
not mark slots 44/74/75/133 as supported until the backing, mapping
generation, remap retirement, write visibility and alias contract is
implemented and tested. No standalone fake DLL may be shipped with a
title. No raw pointer access, XMem import or physical hardware claim.
