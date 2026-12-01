# MVP Step 3C — explicit runtime capacity

## Policy and boundaries

The previously accepted synthetic 128 MiB logical/physical, 32 MiB
arena profile remains unchanged. Larger capacities require explicit
WORMHOLE_NATIVE_MVP_CAPACITY=1 and matching validation in the native
host and guest factory. The launcher accepts these explicit MiB values:

| Parameter | Accepted range/relationship |
| --- | --- |
| logical | 128..8192 |
| arena | 32..4095 (existing 32-bit inline-root aperture) |
| physical | arena + 64 <= physical <= logical |
| live reserve | 64..1024 for hardware; absent for software |

This is a candidate qualification configuration, not an automatic
production allocation policy. The 64 MiB gap is a minimum, not a
guarantee that staging and image demands fit. Physical cap covers the
existing Vulkan Store accounting (buffers, arena, images, heaps);
it does not cover every allocation by the driver, Wine or XMem.
An explicit hardware reserve requires VK_EXT_memory_budget; the
existing per-heap live admission and static heap capacity guards
remain authoritative. Software can run without this extension.

The fixed synthetic profile rejects implicit physical/live-reserve
overrides. The new profile does not expand the per-resource 1 GiB
limit or the single contiguous arena, add general residency, or
make the engine suitable for arbitrary title workloads. An arena is
allocated lazily on first use; while live views remain, it cannot be
trimmed or grown. These are known remaining capacity constraints.
Larger budgets must be chosen against current free VRAM and system
RAM, not the advertised GPU capacity alone. Do not prescribe a title
budget without physical evidence.

## Qualification

The portable host and Python tests reject missing or malformed numeric
parameters, insufficient space outside the arena, an oversized physical
cap and invalid reserve policy. PE CI uses the actual factory with bad
capacity parameters and expects E_NOTIMPL before RPC; its positive
production-name loader test creates a device with the explicit profile.

The existing arena pressure test is reused with 256 MiB logical,
192 MiB physical and a 96 MiB arena. While a placed view retains that
arena, a 104 MiB staging allocation must fail; after releasing the
view, the empty arena can be reclaimed and the same allocation must
succeed. Recreate backing, verify retained bytes and reject stale handles.
This is a targeted software Vulkan test, not a laptop pressure estimate.

Local full qualification accepts optional --logical-mib,
--physical-mib, --arena-mib and --reserve-mib arguments; the same options
can be passed to mvp_runtime.py launch. All three size arguments must
be supplied together, and hardware requires the reserve. The selected
profile is recorded in the run receipt, leaving the sealed bundle and
the accepted original receipt unchanged. It can be combined with
--xmem-fixture for synthetic combined testing. Actual XMem and title
execution remain outside the scope.

## Development disposition

Stacked branch mvp/production-capacity keeps fcd146e fixed while its
combined XMem CI runs. No qualification result is claimed for the new
capacity code until receipts are available. Proceed to window lifecycle
after the targeted gates; retain physical qualification as a later
consolidated gate rather than repeating earlier accepted tests.
