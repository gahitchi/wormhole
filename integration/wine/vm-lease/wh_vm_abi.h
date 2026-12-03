/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Private fixed-width Wine/Wormhole protocol, AMD64 only. */
#ifndef WINE_WH_VM_ABI_H
#define WINE_WH_VM_ABI_H
#define WH_VM_ABI_MAGIC 0x5748564d00000001ULL
enum wh_vm_op { WH_VM_QUERY = 0, WH_VM_ALLOCATE = 1, WH_VM_ACQUIRE = 2,
                WH_VM_RELEASE = 3, WH_VM_PUBLISH = 4 };
struct wh_vm_call
{
    ULONG op, offset, value, reserved;
    ULONGLONG arg, result;
};
#endif
