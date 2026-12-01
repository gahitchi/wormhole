# Native Vulkan foundation receipts

## Initial complete software GPU run

- Commit: 3518741c11b1c2c4457b908aa178f13c4fd8f5c3
- Workflow: [46546305113](https://github.com/gahitchi/wormhole/actions/runs/46546305113)
- Lavapipe job: [142297834087](https://github.com/gahitchi/wormhole/actions/runs/46546305113/job/142297834087)
- Conclusion: success. PE/Wine optional job was skipped on this run.
- Rust: 1.85.1, software adapter llvmpipe (LLVM 20.1.2, 256 bits).
- Six Rust tests and two Python tests passed.
- LLVM GFX1030 assembler independently matched both scalar-add words and s_endpgm.
- Four SPIR-V modules validated against Vulkan 1.3.
- Independent C and Rust fixture encoders produced identical bytes.
- Three native executions passed the CPU reference byte comparison with zero reported validation errors.
- Deliberately red fragment shader was rejected with backend readback mismatch.

| Sample | Fixture elapsed ns | Logical bytes | Explicit VkDeviceMemory allocation bytes | Readback bytes | Commands | Pipeline objects built |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 44312572 | 768 | 1280 | 768 | 6 | 3 |
| 2 | 6983952 | 768 | 1280 | 768 | 6 | 3 |
| 3 | 7331319 | 768 | 1280 | 768 | 6 | 3 |

Median fixture elapsed: 7331319 ns. Median process wall: 113802772 ns.
These are tiny software-rendered fixture measurements, not GPU frame times,
VRAM residency, game startup time or FPS. The differences among samples are
not a controlled cache comparison. No title execution or gameplay verified.

Fixture SHA-256: 42c477a4f8b10524c8f98a05569066dc9c6043ea0011ebd7fea42777df08f05d

The subsequent commit captures Cargo.lock from this workflow's printed
generated file. A new locked-build/PE-Wine run is required for subsequent
changes, and hardware validation remains independent.
