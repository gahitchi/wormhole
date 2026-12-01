# V06E — Native host transport

A real Windows x64 PE client under Wine connects to a Rust Linux host.
The host owns the native V06 session and performs real Vulkan operations.
The initial transport is a private loopback TCP connection, with a
32-byte random per-process token delivered by a mode-0600 ready file.
Only one peer is accepted; messages are size-bounded, length-checked,
time-limited, and rejected on invalid status. No command file transport
and no PC D3D12 call. This is a correctness-first synchronous protocol,
not the final high-throughput shared-memory design. No remote bind.
The caller must keep the ready file and token private.

The PE fixture creates two buffers, writes, fills, copies and verifies
64 bytes, checks the timeline and rejects a stale resource. A failed
connection cannot be interpreted as GPU success. Hosted CI pending.
The native host accepts explicit absolute shader paths; no title inputs
are used. COM frontend remains separate.
