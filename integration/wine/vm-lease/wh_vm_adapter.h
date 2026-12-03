/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Included in the pinned Wine virtual.c after map_view and delete_view.
 * Private Unix-side functions, not PE exports or a syscall ABI.
 * Do not enable for title use until every mutation path is reviewed. */
static NTSTATUS wh_vm_status(enum wh_vm_result result)
{
    switch (result)
    {
    case WH_OK: return STATUS_SUCCESS;
    case WH_INVALID: return STATUS_INVALID_PARAMETER;
    case WH_UNKNOWN: return STATUS_NOT_FOUND;
    case WH_BUSY: return STATUS_DEVICE_BUSY;
    case WH_LIMIT: return STATUS_NO_MEMORY;
    default: return STATUS_UNSUCCESSFUL;
    }
}

/* The registry belongs to Wine's authoritative view tree. Verify the
 * entire small private RW view before admitting a lease or publishing. */
static BOOL wh_vm_live(const struct wh_vm_view *owned)
{
    struct file_view *view;
    unsigned int offset;
    const unsigned int rw = VPROT_COMMITTED | VPROT_READ | VPROT_WRITE;
    if (!owned || !owned->identity) return FALSE;
    view = find_view((void *)owned->base, WH_VM_BYTES);
    if (!view || view != owned->identity || view->base != (void *)owned->base ||
        view->size != WH_VM_BYTES || view->protect != rw) return FALSE;
    for (offset = 0; offset < WH_VM_BYTES; offset += 4096)
        if (get_page_vprot((char *)view->base + offset) != rw) return FALSE;
    return TRUE;
}

NTSTATUS wine_wh_vm_allocate(void **out)
{
    struct file_view *view;
    sigset_t sigset;
    NTSTATUS status;
    const unsigned int rw = VPROT_COMMITTED | VPROT_READ | VPROT_WRITE;
    if (!out) return STATUS_INVALID_PARAMETER;
    server_enter_uninterrupted_section(&virtual_mutex, &sigset);
    /* Explicit internal allocation, never adoption of an existing address.
     * Match the narrow observed 64 KiB private RW class. */
    status = map_view(&view, NULL, WH_VM_BYTES, MEM_RESERVE | MEM_COMMIT, rw,
                      0, 0, granularity_mask);
    if (!status)
    {
        status = wh_vm_status(wh_vm_register(&wh_vm_state, view, (uintptr_t)view->base));
        if (!status && !wh_vm_live(wh_vm_by_identity(&wh_vm_state, view)))
            status = STATUS_ACCESS_DENIED;
        if (status) delete_view(view);
        else *out = view->base;
    }
    server_leave_uninterrupted_section(&virtual_mutex, &sigset);
    return status;
}

NTSTATUS wine_wh_vm_acquire(void *base, ULONGLONG *cookie)
{
    struct file_view *view;
    struct wh_vm_view *owned;
    uint64_t id = 0;
    NTSTATUS status = STATUS_NOT_FOUND;
    sigset_t sigset;
    if (!base || !cookie || (uintptr_t)base % WH_VM_BYTES) return STATUS_INVALID_PARAMETER;
    server_enter_uninterrupted_section(&virtual_mutex, &sigset);
    view = find_view(base, WH_VM_BYTES);
    owned = wh_vm_by_identity(&wh_vm_state, view);
    if (owned && owned->base == (uintptr_t)base && wh_vm_live(owned))
        status = wh_vm_status(wh_vm_acquire(&wh_vm_state, view, (uintptr_t)base, &id));
    if (!status) *cookie = id;
    server_leave_uninterrupted_section(&virtual_mutex, &sigset);
    return status;
}

NTSTATUS wine_wh_vm_release(ULONGLONG cookie)
{
    sigset_t sigset;
    NTSTATUS status;
    server_enter_uninterrupted_section(&virtual_mutex, &sigset);
    status = wh_vm_status(wh_vm_release(&wh_vm_state, cookie));
    server_leave_uninterrupted_section(&virtual_mutex, &sigset);
    return status;
}

NTSTATUS wine_wh_vm_publish(ULONGLONG cookie, ULONG offset, ULONG value)
{
    struct wh_vm_view *owned;
    sigset_t sigset;
    NTSTATUS status = STATUS_NOT_FOUND;
    if (offset % sizeof(ULONG) || offset > WH_VM_BYTES - sizeof(ULONG))
        return STATUS_INVALID_PARAMETER;
    server_enter_uninterrupted_section(&virtual_mutex, &sigset);
    owned = wh_vm_resolve(&wh_vm_state, cookie);
    if (wh_vm_live(owned))
    {
        __atomic_store_n((ULONG *)(owned->base + offset), value, __ATOMIC_SEQ_CST);
        status = STATUS_SUCCESS;
    }
    server_leave_uninterrupted_section(&virtual_mutex, &sigset);
    return status;
}

/* Called only by the appended Wine private Unix-call entry. No Windows
 * syscall number or information class is used. */
NTSTATUS wine_wh_vm_dispatch(void *args)
{
#if defined(__x86_64__) && defined(_WIN64)
    struct wh_vm_call *p = args;
    void *base = NULL;
    NTSTATUS status;
    if (!p || p->reserved) return STATUS_INVALID_PARAMETER;
    switch (p->op)
    {
    case WH_VM_QUERY:
        if (p->arg || p->offset || p->value) return STATUS_INVALID_PARAMETER;
        p->result = WH_VM_ABI_MAGIC;
        return STATUS_SUCCESS;
    case WH_VM_ALLOCATE:
        if (p->arg || p->offset || p->value) return STATUS_INVALID_PARAMETER;
        status = wine_wh_vm_allocate(&base);
        if (!status) p->result = (ULONG_PTR)base;
        return status;
    case WH_VM_ACQUIRE:
        if (p->offset || p->value) return STATUS_INVALID_PARAMETER;
        return wine_wh_vm_acquire((void *)(ULONG_PTR)p->arg, &p->result);
    case WH_VM_RELEASE:
        if (p->offset || p->value) return STATUS_INVALID_PARAMETER;
        return wine_wh_vm_release(p->arg);
    case WH_VM_PUBLISH:
        return wine_wh_vm_publish(p->arg, p->offset, p->value);
    default:
        return STATUS_INVALID_PARAMETER;
    }
#else
    return STATUS_NOT_SUPPORTED;
#endif
}
