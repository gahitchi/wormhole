# Continuous integration

The native platform workflow builds the standalone Linux pressure prototype with GCC and Clang, runs AddressSanitizer and UndefinedBehaviorSanitizer, and repeats the native checks using Arch Linux userspace. The Arch image is rolling; the workflow records its image digest. It does not test the Arch host kernel or NVIDIA GPU.

Runs are triggered by pushes to development branches and pull requests into main/develop. The workflow uses standard Ubuntu-hosted runners, read-only repository permissions and no secrets. No proprietary inputs or private captures are required.

The runtime and Rust crate are not yet imported. Add native Rust/Windows ABI/shader jobs as their actual build targets become available. CI success is evidence for the tested commit only; it is not gameplay verification.
