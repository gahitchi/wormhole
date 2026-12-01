# V02D hardware receipt and V02E staging

User-provided output at revision 4e6f10b418046584b06a85ee1861e3700faac3e8.
NVIDIA RTX 4050 (10de:28e1), driver 620.73.04, Vulkan 1.4.357.

- Pending: observed=1 retire_after=2 free_range_rejected=true.
- Completed: timeline=3 old_generation=1 new_generation=3 offset=0.
- V02 RECYCLE PASS gpu_submissions=2 allocations=1 reused_offset=0
  checked_bytes=512 early_reuse_rejected=1 stale_handle_rejected=1
  validation_errors=0 block_bytes=512.

Hardware proof of single-queue range retirement on NVIDIA. However, the
Lavapipe CI run 46619709079 subsequently reported SYNC-HAZARD-WRITE-AFTER-WRITE
on the aliased memory in the second submit. The correction inserts an explicit
global transfer-write to transfer-write memory dependency before reuse, not a
barrier scoped to the new buffer handle. Cross-driver qualification requires
a passing corrected CI run and focused hardware regression. This is not
proof of persistent allocator integration or multi-queue lifetimes.

## V02E

Two new strict policies: staged requires device-local backing and never
maps it, even on unified-memory drivers; device also requires the chosen
memory type not to be host-visible. Both initialize backings through
VkBuffer transfers and read outputs through a separate coherent staging
buffer. The staging allocation is included in existing per-heap and total
caps and allocation-count reservation. Staging prefers non-local coherent
memory when available. Upload opcode 15 is a bounded synthetic host
pattern (a handle, b offset, c size, d starting u32, e/f/g zero).
Every successive u32 increments with wrapping. The CPU reference and
GPU upload/dispatch/transfer results are compared, including guard bytes.
Aggregate upload bytes are bounded to 16 MiB. Staging memory remains
allocated until observed GPU completion. Software CI exercises staged
mode; NVIDIA hardware must exercise strict device mode.

Not yet a general Xbox upload ABI, asynchronous staging ring, noncoherent
memory support, transfer-queue scheduler or persistent allocator. Real
Xbox heap integration and V00 source acquisition remain open.
