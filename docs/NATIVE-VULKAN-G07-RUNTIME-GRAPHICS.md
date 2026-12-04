# G07 runtime graphics compiler boundary

This branch enables an opt-in host-local compiler on an exact graphics package cache miss. Set `WORMHOLE_NATIVE_GRAPHICS_JIT_SCRIPT` to an absolute path to a trusted Python script. The launcher must configure a translator independently; the existing pinned raw RDNA2 compiler is not automatically compatible with the current root-buffer raster ABI.

Protocol:
- stdin: three little-endian u32 lengths, then root signature, original vertex shader, original pixel shader.
- stdout: exactly one WHPSO1 package (magic WHPSO1 followed by two NUL bytes, five little-endian u32 lengths, then the three exact input blobs and VS/PS SPIR-V).
- stderr: diagnostics; nonzero exit rejects the request.
- Output is capped at the existing package limit; GNU timeout bounds the invocation. The compiler must read the request before producing its response.
- Both output modules are independently checked using host-installed `spirv-val` (Vulkan 1.3 target, bounded validation time), not just the translator's status.
- Existing root, shader reflection, linkage and Vulkan pipeline admission remain authoritative. Exact cache hits do not invoke the compiler. Admitted pairs are reused in the existing session-local family registry.

The protocol does not implement a retail ISA translator, remove current shader ABI restrictions, or imply hardware/game qualification. Existing pretranslated paths are preserved. No guest data is uploaded by this interface.
