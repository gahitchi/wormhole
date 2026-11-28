# Borrowed shader inputs

The candidate removes the extra code.to_vec() from the always-synchronous translated direct compute path. In opt-in bounded mode it also moves cloning of device/root handles behind admission and borrows the shader bytes rather than allocating another Vec. The legacy deferred direct compute path still owns its inputs. Scoped helper lifetime and the original source slice validity are required; no guest pointer is retained after a synchronous return.

For bounded large compute streams the original native stream descriptor is passed to the existing synchronous Device2 path, avoiding code.clone() and the detached compute-only reconstruction with Flags NONE. This changes which native API is used in bounded mode; it is a candidate correctness improvement, not proven equivalence. Legacy stream behavior is unchanged.

This is not zero-copy end-to-end: shader translation, descriptor construction, upstream cache reads and driver memory are still separate. This does not resolve admission before all allocations, byte accounting, driver backpressure or GPU behavior. The generator is anchor-checked and review-only. CI transforms pinned public sources; the actual local modified source must be tested separately using the Windows-target build. No performance result is asserted.
