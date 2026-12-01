# V01 hardware receipt

User-supplied qualification stdout, 2026-12-01, revision
14618833fd2518b1837658efadd38e9fd7857d02, exit 0.
Arch Linux 7.3.6-arch1-2, Rust 1.100.0, NVIDIA RTX 4050 Laptop GPU
(Vulkan vendor/device 10de:28e1), driver 620.73.04, Vulkan device 1.4.357,
validation layer 1.4.363. 6141 MiB total GPU memory; 5271 MiB free at inventory.

- Three matched byte readbacks, zero reported validation errors.
- Each: six commands, 768 logical bytes, 1280 explicit allocation bytes,
  three pipeline objects, 768 output bytes.
- Fixture elapsed ns: 40717018, 4013844, 3969282.
- Fixture SHA-256: 42c477a4f8b10524c8f98a05569066dc9c6043ea0011ebd7fea42777df08f05d
- Binary SHA-256: ca7578d0a5024de81ca281e744ae6bb7d14e1b7415c411f06311b353496fb4e9
- HARDWARE FOUNDATION PASS device=10de:28e1 scope=synthetic.

V01 hardware exit satisfied on the supplied receipt. Raw per-run log and
capability details have not yet been provided. No title, FPS or VRAM residency
claim. Do not rerun this baseline without a concrete reason.

## V02 next increment

Batch suballocation groups compatible host-coherent buffers by Vulkan memory
type and aligns every placement to its memory requirements. Dedicated
requirements/preferences are honored. Images remain separate; no mixed
buffer/image pooling. No in-flight reuse, noncoherent mapping, sparse paging,
or Xbox heap ABI yet. The focused pool fixture checks nonzero offsets,
distinct buffers, aliasing, eviction and untouched guard bytes.
