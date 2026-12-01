# V03A compiler receipt and V03B execution boundary

User-supplied output at d0a8559ad9671081f804da290a3d96baac63ee10:
two translations in full mode and two in split mode, all pass spirv-val.
Compiler workflow 46622837365 and foundation workflow 46622837086 passed.
Local receipt archive not yet uploaded. Translation is not GPU execution.

V03B uses the existing native Vulkan allocator, device addressing, staging,
queue and synchronization helpers to execute trusted V03A fixture modules.
A 1024-byte GPU arena initialized to a sentinel contains output at guest
VA 256. Two SGPRs pass that VA; heap base is the actual buffer address.
Code base is zero because these listings do not use it. Push constants
are 144 bytes or 128 bytes with a separate 16-byte UBO at set 1 binding 0.
Every word is checked, including untouched guards: wave32 must write 0..31,
wave64 must write 40 across 64 lanes. Native wave32 requires a 32-lane
compute subgroup; wave64 uses workgroup emulation, not a 64-lane subgroup.
Feature/float-property and push-constant limits fail closed. No general
guest VA, bindless resources or real RDNA2 binary ingestion is asserted.

Only split wave64 is attempted on Lavapipe (reported subgroup size eight).
NVIDIA attempts all four variants; unsupported properties are reported,
not silently bypassed. Test runner checks V03A module hashes and metadata.
This entry point is not intended for untrusted shaders or title data.
