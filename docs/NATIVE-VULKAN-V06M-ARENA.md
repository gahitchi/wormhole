# V06M — Shared bulk transfer arena

The Linux host creates a private 16 MiB file next to the mode-0600 ready
file, before publishing readiness. The PE client opens a Wine mapping
of the same file. The authenticated loopback socket remains the control
channel. Buffer upload/readback RPCs use 20-byte metadata frames;
payload bytes travel via the shared file mapping rather than TCP.
The client serializes access and waits for acknowledgement, with a
memory barrier before publish and after receive. The Linux host uses
positional file I/O against the same backing, stages to/from coherent
Vulkan memory, and never interprets foreign pointers. Failed readback
does not publish caller output. No claim of Vulkan zero-copy or actual
XMem aliasing: this is a shared bulk staging channel.

The PE fixture verifies a full 1 MiB patterned GPU copy and out-of-range
readback rejection with untouched output. Existing Xbox and PSO fixtures
also use the shared transfer path when launched by the runner. Hosted
qualification pending. The initial single-peer synchronous protocol is
not the final asynchronous transport.
