# V06R — Timeline-backed asynchronous copy subset

Native copy submission can return a real VkSemaphore timeline ticket
without waiting for that newly submitted work. One batch may be in
flight. Before reuse of the command pool, host resource operations,
or the old batch executor, the native session drains pending work.
Session destruction waits for device idle. The original synchronous
copy path is preserved. No Vulkan handles cross the PE boundary.

The experimental PE copy queue opt-in WORMHOLE_NATIVE_ASYNC_COPY=1
uses the ticket protocol for non-XMem copies; staged XMem copies stay
synchronous. Queue Signal stores a pending guest 64-bit value and
GetCompletedValue only publishes it once the native timeline is
observed complete. Queue Wait/null-event wait can wait for an already
queued known ticket. One pending signal per fence; future non-null
event notification and general queue-to-queue scheduling reject.
The fixture checks the actual async marker, a one-MiB GPU roundtrip,
64-bit fence and release before readback. The GPU may complete before
first poll: no assertion of measured overlap or throughput.

This is not a complete asynchronous D3D12 queue engine. One physical
queue, one in-flight native batch, synchronous resource mutations,
no future event worker, async graphics, or general fence graph.
Hosted qualification pending.
