# V03B NVIDIA execution receipt and software float-control correction

User-supplied output at f5b7e838647aae0f9ef92dd919bd26f0652fe6be.
NVIDIA 10de:28e1, driver 620.73.04, Vulkan 1.4.357, physical subgroup 32.
All four original translated modules executed with zero validation errors:
wave32/full, wave64/full, wave32/tail, wave64/tail. Each used a 1024-byte
device-only arena and 2048-byte staging; tail variants used a separate
64-byte Vulkan allocation for the 16-byte UBO. Guest VA 256; 4096 bytes
checked across the four runs. V03 TRANSLATED GPU PASS modules=4
software_only=false. This accepts the narrow shader ABI and one cross-half
wave64 read, not general wave64, title execution, or a performance claim.

Foundation run 46623616121 passed. Compiler run 46623616254 failed at
the software-only GPU test: translated fixture float-control property
unavailable. The pinned compiler declares float controls even for the
integer listings. Keep the four hardware variants with their original
modes; separately compile the exact synthetic integer listings using the
upstream --no-float-controls switch for Lavapipe. Only the CPU-selected
wave64 split-ABI execution can accept the absence of both modes; actual
SPIR-V modes are inspected. The wrapper checks the original integer
listing, metadata and hash. Never use this profile to qualify game
floating-point semantics or silently relax hardware requirements.
The correction does not change NVIDIA shader execution, so its accepted
hardware receipt is retained; no repeated hardware gate is requested.
