# V06F — Integrated native runtime checkpoint

The integrated checkpoint combines V06A stateless ABI, V06B persistent
session and driver cache, V06C persistent buffer objects, V06D reviewed
Xbox base device/resource/queue copy ABI, and V06E actual Wine PE transport.

The direct PE RPC fixture exercises persistent transfer plus a mixed V04
compute/raster command stream (272 independently checked output bytes).
The separate Xbox COM fixture exercises actual factory and resource slots
and recorded native GPU copies, not the custom batch protocol directly.
Neither fixture loads a title. The physical qualification script is:
```sh
bash tools/native-vulkan/qualify_v06_runtime.sh FULL_COMMIT NEW_OUTPUT_DIR
```
The device selector defaults to 10de:28e1; strict hardware identity and
synchronization validation required. This is separate from pending V05
hardware qualification. Logs and identities are retained; only a successful
run's own build and Wine prefix are removed. Hosted and physical results
must be checked, not inferred from code.

## Exit blockers (V06 not complete)

The production Xbox provider integration needs a backend-neutral actual
device ABI for the requested extended interfaces; general heaps/placement,
guest CPU/GPU VA, persistent images/views, descriptor heaps/root signatures,
PSOs and arbitrary translated shader binding; real Xbox command and inline
packet semantics; asynchronous queue/fence and present/swapchain integration;
launcher/provider selection without overwriting the reference provider;
and private integration evidence. Current C ABI batches recreate their
resource and pipeline objects per submission. The bounded COM frontend
supports copy only and the transport serializes GPU calls. No title
initialization or native gameplay claim. The existing D3D12 backend
is preserved. Continue V06 rather than declare V07 readiness.

## Copy queue batching

The Xbox Execute slot now marshals all recorded copy commands as a single
bounded RPC request, validates all native resource ranges before issuing any
work, and records the entire batch in one Vulkan command buffer and timeline
submission. Transfer dependencies are emitted for overlapping ranges with at
least one write; independent ranges share the command buffer without added
barriers. A rejected second command must leave the first unexecuted.
This is not asynchronous queue execution or a measured performance result.
