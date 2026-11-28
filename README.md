# Wormhole

**An independent, Arch Linux-first Xbox Series X|S compatibility runtime targeting near-native execution.**

Wormhole is being developed as a downstream of [TuxBox](https://github.com/brcly/TuxBox). The project prioritizes semantic correctness, minimum runtime overhead, low memory consumption and sustained gameplay performance.

> Status: project bootstrap. The runtime has not been imported into this repository yet. No retail title support, native-speed gameplay or hardware performance claim is established by this repository.

## Design priorities

- Execute compatible guest x86-64 instructions directly on the host CPU.
- Use Rust for performance-critical runtime components, with C, C++ or assembly where measured benefit warrants it.
- Retain the D3D12/Proton reference backend while investigating direct RDNA2-to-SPIR-V translation and Vulkan execution.
- Minimize redundant shader compilation, copies, allocations, thread creation and synchronization.
- Prioritize Intel x86-64 and NVIDIA Vulkan on Arch Linux, including memory-constrained laptops.
- Preserve correctness: diagnostic fallback execution is not equivalent to verified rendering.

## Development

- [Architecture](docs/ARCHITECTURE.md)
- [Roadmap](docs/ROADMAP.md)
- [Status and verification](docs/STATUS.md)
- [Source import and provenance](docs/IMPORT.md)
- [Contributing](CONTRIBUTING.md)
- [Security](SECURITY.md)

Wormhole is independent of TuxBox and is not affiliated with Microsoft or any game publisher. Users must supply their own lawfully obtained inputs. No proprietary game executables, SDK files, extracted title shaders or private captures are distributed.

## License

New Wormhole code is GPL-3.0-only. Imported TuxBox code retains Apache-2.0 notices and applicable license terms. See [LICENSE](LICENSE), [LICENSES/Apache-2.0.txt](LICENSES/Apache-2.0.txt) and [LICENSING.md](LICENSING.md).
