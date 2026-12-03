# V07 command-list slot 71 — 2026-12-03

Engine ae8cef80 with observer 80cd91b6 passed all five observer tests and both physical retail controls. Direct and compute pool reset controls each executed four successful resets, and the title itself recorded one successful direct pool reset at slot 139. The next unsupported method is GraphicsCommandList slot 71, main-image return RVA 0x4ed46aa (vtable byte offset 0x238). No successful title presentations or reported Vulkan validation errors. The host log ends with peer disconnected with live session.

Slot 71 is not bound in the current base list table or its retail copy. Slot 72 is the existing address-based timestamp method; adjacency is not sufficient to infer the slot 71 contract. Establish argument and return semantics from authorized local evidence before adding a binding. Preserve all prior qualification gates and avoid guessing raw packet or synchronization semantics. Raw private artifacts stay local. See ae8cef80-title.json for the reported receipt. No new implementation or gameplay success claimed.

## Local call-site evidence

The user-provided call-site inspection establishes a five-argument call: list receiver, computed address, caller-supplied 32-bit value, zero fourth argument and zero fifth argument. Return status is not checked at this call site. The address helper uses a global base plus a frame-like index scaled by 72 bytes and an element index scaled by four bytes. This supports an immediate DWORD write hypothesis, but does not prove the actual SDK method name, address domain, width of the store, memory registration, or synchronization semantics. A nearby use of the same vtable byte offset on a different receiver must not be interpreted as the same interface.

The existing slot 72 implementation records a timestamp query/resolve pair; it cannot represent an arbitrary 32-bit payload. A correct immediate-write path would need explicit ordered recording, retained destination ownership, preflight/range checks, ordered host execution, and separate external memory synchronization if the destination is XMem-backed. Do not write to arbitrary process addresses, treat the method as a no-op, or alias it to timestamp_at.

Next resolve the address producer's global base provenance and inspect local call sites for the wrapper, using bounded static diagnostics only. If static evidence cannot establish ownership, add a fail-closed provider-side classification diagnostic (native VA, registered addressed resource, unknown) before any write implementation. No production provider change in this checkpoint.
