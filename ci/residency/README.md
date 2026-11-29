# 0011 — Residency workload

Baseline: backing-attribution candidate from 2116fec, reconstructed against pinned public TuxBox. Run `RUSTUP_TOOLCHAIN=1.100.0 python3 ci/residency/run.py engine` against the reconstructed engine.

The harness extracts the exact production generic descriptor map (omitting only the Windows import, COM constructor and separate original tests), Room::spill, first_held, and Attribution::add. It exercises them without D3D12, Vulkan or real texture allocations. The 35,000 synthetic texture reservations, 16,000 first-use textures, 577 modeled render heaps (3,502 MiB combined), 6 GiB card, 1,536 MiB reserve, 7,131 MiB guest pages and 15 GiB nominal host budget define a deterministic stress workload, not a title trace.

The modeled initial all-live flush and hypothetical first-use-only policy deliberately differ. The latter is not a production change and has no proof of GPU synchronization correctness. Whole-heap gathering can erase its benefit. Bytes represent mapped tile estimates; the nominal RAM sum excludes driver, OS, sharing, and transient allocations. No real memory savings are claimed. Timing includes collection and is informational only. Allocation ordering is deterministic by texture ID, unlike native pointer order. No game files or captures are used.

Next: test actual provider mapping/publication behavior on the local RTX 4050 using focused synthetic fixtures, including already-submitted work held by a GPU label. Do not remove full flush behavior before proving synchronization.
