/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Included from ntdll/time.c: append-only private Unix call, no syscall. */
#if defined(__x86_64__) && !defined(__arm64ec__)
NTSTATUS WINAPI wine_wh_vm_control_v1(ULONG op, ULONGLONG arg, ULONG offset,
                                      ULONG value, ULONGLONG *out)
{
    struct wh_vm_call p = {op, offset, value, 0, arg, 0};
    NTSTATUS status;
    if ((op <= WH_VM_ACQUIRE && !out) || op > WH_VM_PUBLISH)
        return STATUS_INVALID_PARAMETER;
    status = WINE_UNIX_CALL(unix_wh_vm_control, &p);
    if (!status && op <= WH_VM_ACQUIRE) *out = p.result;
    return status;
}
#endif
