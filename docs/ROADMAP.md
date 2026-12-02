# Roadmap

1. Import a reviewed source baseline and consolidate the existing runtime.
2. Integrate reviewed scheduler, memory, shader, graphics and CPU/ABI changes.
3. Polish Arch Linux integration and baseline the reference backend.
4. Prototype direct RDNA2-to-SPIR-V translation with independent semantic oracles.
5. Prototype direct Vulkan execution where profiling demonstrates a benefit.
6. Measure rendering accuracy, frame times, memory pressure, input latency and stability on target hardware.

Source inspection, generated patches and reference models do not establish native compilation or GPU execution. Reuse accepted receipts where applicable; prioritize forward runtime progression.

## Approved V08 extension — heterogeneous multi-GPU scheduling

After V07 title initialization succeeds, qualify optional independent Intel
integrated and NVIDIA discrete Vulkan device contexts. Keep the primary
rendering path on the discrete GPU. Do not require a homogeneous Vulkan
device group or assume cross-vendor external memory/semaphore interoperability.

1. Enumerate and pin device identity, queue families, memory types and budget,
   external handle support and feature compatibility.
2. Qualify independent device contexts and per-device pipeline caches; leave
   the existing single-GPU path and D3D12 provider unchanged.
3. Test supported cross-device memory and synchronization; use bounded host
   staging when direct sharing is unavailable. Establish data correctness.
4. Model transfer, queue, memory, CPU and thermal costs. Select only independent
   preprocessing or compute tasks with measured positive net benefit.
5. Benchmark single versus dual GPU on the target laptop: frame-time tails,
   throughput, VRAM/RAM, power, temperature, correctness and stability.
6. Admit offload only where reproducible measurements improve the single-GPU
   baseline; fall back automatically when the secondary device is unavailable
   or not beneficial. No claimed performance uplift without receipts.

This extension belongs to V08, not the V07 launch critical path.
