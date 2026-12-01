# V05D3 XG source and GPU qualification

Imported exact TuxBox xg-layout pin, Apache-2.0 notices preserved;
three HRESULT-import-only portability changes and standalone metadata.
Unchanged source/license blobs checked against upstream tree before
commit. Upstream host tests run under the foundation workflow's Rust
1.85.1. Wormhole adds known-offset adapter tests independently of the
optimized address-run implementation. Actual recorded native replay
detiles a 7x5 RGBA8 array layer from a 4 KiB tile, a packed BC1 3x2 mip,
and a linear 3x2 BGRA8 subresource with 256-byte source rows. Each
passes through a native optimal-tiled VkImage, then reads back to a
guarded buffer. Two submissions, 192 checked bytes, seven invalid
recorded operations rejected. All three are transfer-only: no new
graphics shader is required. Native copy runs are an initial correctness
path, not yet a performance claim or full guest texture ingestion.
General 64 KiB swizzle, bank variants, metadata, depth, and retile remain
open. No title input in CI.
