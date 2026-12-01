# V01 hardware qualification

Run tools/native-vulkan/hardware-qualify.sh from a clean checkout. It
requires the Vulkan loader, NVIDIA driver, Khronos validation layers,
vulkan-tools, spirv-tools, glslang, a C compiler, Python and Rust. It never
launches a title, installs packages, or touches a game prefix.

The explicit selector is a Vulkan vendor/device ID pair (default 10de:28e1),
not a bus address. It rejects CPU devices, ambiguity, and mismatch; the
software-only CI includes a negative control. The new inventory reports
available (not necessarily enabled) descriptor, device-address and subgroup
features and memory properties for the selected adapter. A supported subgroup
size is not evidence that guest wave64 semantics are correct.

The hardware script verifies actual compute, transfer and raster output using
the already accepted synthetic fixture. It records source revision, hashes,
selected device, driver inventory and repeat receipts. It removes its own
build directory after success; failures preserve it for inspection. No
proprietary title input is expected. Do not send private title files or
unrelated local data.

This is the V01 hardware exit check plus a narrow V02–V05 physical-GPU
control. It does not establish real Xbox ABI compatibility, hardware VRAM
residency or gameplay. V00 upstream source audit remains open.
