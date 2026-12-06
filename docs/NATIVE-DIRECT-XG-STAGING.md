# Direct mapped XG transfers

Native microtile, legacy tiled and projected mip transfers share the existing
qualified XG layout plans. Copy directly between the caller's tiled data and
the private coherent Vulkan staging allocation, instead of allocating an
additional full linear Vec for every transfer. On readback, retile directly
from the retired staging allocation into a bounded output buffer, preserving
guest padding. The CPU output is still required by the existing RPC contract.

No change to the guest layout, image usage, synchronization, or shader ABI.
Staging ownership remains private, mapping slices are confined to an exclusive
Store borrow, and host_access checks pending hazards. A failed transfer drains
pending work before destruction; unprovable retirement retains staging
ownership. Output allocation uses fallible reservation and the existing host
RAM reserve check. Existing Vulkan and logical budgets still charge staging.

Eliminates one full linear CPU scratch allocation and its additional copying
per transfer. Does not eliminate the original RPC payload, layout-plan metadata,
the staging allocation itself, or the returned tiled output. No measured
title performance or residency claim. A new physical control verifies
malformed input rejection, failed upload/readback admission, unchanged image
state, byte-exact roundtrip with padding, and full staging cleanup. Existing
array, volume, microtile and projected-mip controls exercise the shared path.
