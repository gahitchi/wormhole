# V06A — Native host provider boundary

This is an experimental Linux C ABI, not the Xbox COM provider or a Wine thunk.
The existing V04 packet is the only supported submission contract. No PC D3D12
calls, files carrying command packets, child process per call, proprietary
inputs or fallback backend are needed. The shared library uses the same native
executor as the unchanged CLI interface.

- `wh_native_abi_version`: version 1.
- `wh_native_execute_v1`: validate and lower a complete command stream,
  check exact caller readback capacity before selecting a Vulkan device,
  execute on Vulkan, compare with the reference oracle, check validation
  after teardown and return concatenated readbacks only on success.
- Negative errors leave the output unchanged. Inputs are explicitly bounded.
  Pointer validity and exclusivity are the C caller's responsibility.
- Independent C fixture checks actual fill and green raster bytes, two calls
  with different fill data, invalid header, null pointer, short output, and a
  real shader mutation. Hosted qualification is pending until CI succeeds.

Build with the existing locked Cargo build; Linux produces
`target/debug/libwormhole_vulkan.so`. See fixtures/native-provider-v1.h.

This synchronous batch creates and destroys its Vulkan device and resources
per call. It is an integration checkpoint, not a performance design or
persistent device implementation. The next V06 work is an owned persistent
Vulkan context, feature negotiation, resource lifetime across submissions,
followed by a reviewed Xbox COM frontend and PE-to-host transport. The actual
Xbox ABI, native title execution, present/swapchain and hardware performance
are not established. The reference D3D12 backend is untouched. V05 hardware
queue remains independent.
