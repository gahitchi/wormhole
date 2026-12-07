# Retail rectangular texture copying

The native ordered image protocol adds operations 16 (readback), 17 (upload),
18 (image-to-image copy) within the existing six-u64 image record. For 16/17
the payload is image, buffer, byte offset, pitch low32/subresource high32,
and packed x/y/width/height in successive u16 fields. For 18 it is destination,
source, destination subresource low32/source high32, packed source x/y and
destination x/y, width low32/height high32.

The planner validates ownership, region geometry, pitch, range and alignment.
Rectangular initialization is tracked separately from complete subresource
definition; bounded union coverage enables partial readback and promotes to
full initialization only when every texel is covered. Failed preflight does
not commit state. Vulkan copies use selected mip/layer and image offsets.
The ordered guest path reuses existing image reference retention and state
checks. Whole buffer CopyResource delegates to the existing buffer copy path.

This covers native-owned single-layer color planes and mip-plane arrays.
External/addressed XG backing, sparse guest mappings, compressed/depth/MSAA,
volume boxes, overlapping self-copies and unaligned staging offsets are
not admitted by this path. New opcodes currently execute synchronously
through the ordered batch; the async guest policy remains unchanged.

```sh
WORMHOLE_NATIVE_TEST_MEMORY_ACCOUNTING=1 WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB=128 cargo +1.85.1 test --manifest-path crates/wormhole-vulkan/Cargo.toml --locked --release --lib native_rectangular_copies_vulkan -- --ignored --nocapture
```

The hosted software Vulkan CI runs the real native rectangular-copy test,
including staged readback padding and ordered image-to-image transfer. A global
transfer dependency protects staging visibility within a batch. Existing full
XG transfers retain their previous admission path; no XG partial execution
is inferred from native-plane success.
