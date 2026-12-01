# V06K — Default committed buffers and allocation queries

Slot 25 signature reviewed against TuxBox 6e2c5dab406139014ed3f710151de023519c4265,
runtime/d3d12/src/device/allocation.rs. The explicit return pointer comes
before the device pointer, unlike Xbox heap GetDesc (slot 8).

The narrow allocation query accepts the same DEFAULT row-major buffer
shape as the placement contract. It rounds each width to 64 KiB, sums
the reservations, checks the existing bounded aggregate limit, and returns
the invalid sentinel for unsupported or invalid descriptors. It is not a
general GPU memory requirements query or Xbox texture layout query.

Slot 27 now supports a DEFAULT buffer in COMMON, using one implicit
device-local heap with a single logical view. No CPU mapping; backing
lifetime and accounting reuse V06J. The independent PE fixture verifies
the allocation query (two buffers requiring 196608 bytes), an invalid
query, and a real upload/committed/readback chain after external resource
release. Hosted qualification pending. No new shader/UAV, guest VA, XMem
or asynchronous queue semantics.
