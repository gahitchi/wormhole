# CLZERO-integrated physical checkpoint — 2026-12-03

Engine c096a8128b2ff991a782c84657cb32bfb386d3a5 passed the consolidated RTX 4050 qualification and 137 portable tests. Standalone Intel CLZERO control passed. All seven hosted audit jobs and execution CI passed (47186438618, 47186438636). Exact receipt and manifest digests are recorded in c096a812-hardware.json. This is not a title execution receipt.

Use observe_v07_clzero.py with the new qualified run, original accepted baseline and an independent control directory containing the pinned retail-device.exe and the new sealed d3d12_xs.dll. No rebuild or receipt mutation. Explicit initialization authorization, timestamp control (including CLZERO installation marker), retail structured SRV/linear image control, exact private module and baseline verification, and original headroom/namespace guards remain required. The observer separately reports title-side handler installation, which is not evidence that the faulting instruction was handled. Examine actual title logs for new exception or interface failure and first present. Prior observer and engine remain independently reproducible.

The previously observed title failure was C000001D at RVA 04e8aa70; the on-disk opcode is CLZERO. No title run with this revision has yet been reported. Actual XMem transfers and gameplay remain open.
