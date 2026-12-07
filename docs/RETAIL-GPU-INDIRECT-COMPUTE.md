# Native GPU-side indirect compute

Single-action retail ExecuteIndirect dispatch signatures now have a
native Vulkan GPU-side route when the session has the BDA/storage-buffer
profile and the captured dense descriptor resources are valid.

1. Validate resource identity, stride, offsets and maximum extent.
2. Gather each 12-byte record and optional count into an owned coherent
   scratch buffer using Vulkan transfer commands.
3. Run a private SPIR-V sanitizer specialized to the physical device's
   workgroup limits. Clamp the count, validate every active record and
   emit zero work for the entire batch if any active record is invalid.
4. Insert compute-to-indirect synchronization and execute the sanitized
   records through vkCmdDispatchIndirect, preserving inter-dispatch
   shader memory ordering.
5. Retire the submission and read a four-byte status (no work, rejected,
   or executed). Argument records are not read by the CPU. Invalid batches
   cannot execute a valid prefix; no-work batches preserve provenance.

The sanitizer pipeline and descriptor set are reused within the session.
The private scratch allocation uses the existing memory budget and
synchronous retirement rules. No shader compiler is needed at runtime.
Final stride padding is not required for either compute execution route.

The prior synchronous readback path remains for sparse descriptor views,
non-BDA sessions, or when descriptor preflight cannot establish validity;
WORMHOLE_NATIVE_GPU_INDIRECT=0 also selects it. Both routes preserve the
64-record and 4096-byte stride limits. The new route still waits for
submission retirement and reads validation status; it is not a fully
asynchronous queue implementation. Graphics indirect execution retains
its separately qualified readback route. Composite signatures, mesh/ray
dispatch and external/addressed guest arguments remain unsupported.

CI executes both compute routes and requires output image readback,
count clamping, zero count and dimensions, invalid-late-record atomicity,
nonzero argument/count offsets, absent count buffer, and exact final
record bounds. No physical GPU or interactive gameplay claim is made.
