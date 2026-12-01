# V02F physical GPU receipt and V00 acquisition checkpoint

## Accepted narrow heap-subset evidence

User-provided output for revision 49d1946b76700d92f50dd7457144183387f993a2.
Arch Linux; NVIDIA RTX 4050 Laptop GPU (10de:28e1), driver 620.73.04.

- One logical heap, 131072 bytes, device-only memory type 1, heap 0.
- One buffer allocation; backing not host-visible and never CPU-mapped.
- Host staging 131360 bytes, memory type 2, heap 1.
- Two placed resource views retain one shared backing after the heap handle
  is released. Three commands, two pipelines, 256 bytes read back.
- Total explicit allocation bytes 262432; elapsed 3587705 ns.
- Zero reported Vulkan validation errors.
- V02 HEAP SUBSET PASS placed=2 backing=1 heap_release_retained=1 rejected=8.

Lavapipe job 142551339664 in workflow 46621270716 succeeded.
Wine job 142551340199 failed compiling the independent heap fixture with
-Werror=misleading-indentation, before executing the new PE fixture.
The x64 descriptor static assertions did not produce diagnostics. The
correction separates fclose handling from the return statement, retaining
-Wall -Wextra -Werror. It does not modify the native engine, shader, or
descriptor bytes. No additional NVIDIA qualification is required for that
formatting-only correction. PE execution remains unverified until the
corrected workflow passes.

This is not a full Xbox heap implementation, game launch, or performance
claim. Real COM objects, guest virtual placement, XMem backing holds and
invalidation, persistent allocation lifetimes, residency transitions and
alias barriers remain open. The existing reference provider is unchanged.

## V00 source acquisition

The maintainer ran tools/native-vulkan/leonida-review.sh successfully.
Reported upstream pin: 05b8a67a96c16eb026177cc0d9278a9fba4d7a39.
205 selected public tracked source files exported. Archive exists on the
maintainer's laptop, but its contents have not yet been received or
reviewed. V00 source acquisition succeeded locally; source audit is open.

Before choosing the actual Xbox-facing adapter, review the exported
manifest and source against the pinned tree, notices, build configuration,
device/command/shader ABI and memory ownership. Compare the Linux host
boundary with the existing reference provider and identify the minimum
runnable integration path. Do not copy upstream code without provenance
and license review. Do not require additional standalone fixture expansion
unless a concrete integration blocker justifies it.
