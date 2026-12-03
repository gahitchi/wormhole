/* SPDX-License-Identifier: LGPL-2.1-or-later */
#include "../wh_vm_state.h"
#include <assert.h>
#include <stdio.h>
int main(void)
{
    struct wh_vm_state s = {0};
    int a = 0, b = 0;
    uint64_t x = 0, y = 0;
    assert(!s.active_views && !wh_vm_overlap(&s, 0x10000, 1));
    assert(wh_vm_register(&s, &a, 0x10000) == WH_OK);
    assert(s.active_views == 1);
    assert(wh_vm_register(&s, &b, 0x10000) == WH_BUSY);
    assert(wh_vm_register(&s, &b, 0x10001) == WH_INVALID);
    assert(wh_vm_overlap(&s, 0xffff, 2));
    assert(!wh_vm_overlap(&s, 0x20000, 1));
    assert(wh_vm_overlap(&s, 1, SIZE_MAX));
    assert(wh_vm_acquire(&s, &a, 0x10000, &x) == WH_OK && x);
    assert(wh_vm_acquire(&s, &a, 0x10000, &y) == WH_OK && y != x);
    assert(wh_vm_resolve(&s, x)->holds == 2);
    assert(wh_vm_release(&s, y) == WH_OK);
    assert(wh_vm_resolve(&s, x)->holds == 1);
    assert(wh_vm_revoke(&s, &a) == 1);
    assert(!s.active_views && !wh_vm_overlap(&s, 0x10000, 1));
    assert(!wh_vm_resolve(&s, x));
    /* Recycle both view object and virtual address, but not its identity. */
    assert(wh_vm_register(&s, &a, 0x10000) == WH_OK);
    assert(wh_vm_acquire(&s, &a, 0x10000, &y) == WH_OK && y != x);
    assert(wh_vm_release(&s, x) == WH_OK);
    assert(wh_vm_resolve(&s, y)->holds == 1);
    assert(!wh_vm_resolve(&s, x));
    assert(wh_vm_release(&s, x) == WH_UNKNOWN);
    assert(wh_vm_release(&s, y) == WH_OK);
    assert(wh_vm_revoke(&s, &a) == 0);
    uint64_t ids[WH_VM_HOLDS];
    assert(wh_vm_register(&s, &b, 0x30000) == WH_OK);
    for (unsigned i = 0; i < WH_VM_HOLDS; ++i)
        assert(wh_vm_acquire(&s, &b, 0x30000, &ids[i]) == WH_OK);
    assert(wh_vm_acquire(&s, &b, 0x30000, &x) == WH_LIMIT);
    for (unsigned i = 0; i < WH_VM_HOLDS; ++i)
        assert(wh_vm_release(&s, ids[i]) == WH_OK);
    assert(wh_vm_revoke(&s, &b) == 0);
    assert(!s.active_views);
    s.serial = UINT64_MAX;
    assert(wh_vm_register(&s, &b, 0x30000) == WH_LIMIT);
    puts("V07 WINE VM STATE PASS overlap=1 reuse=1 revoked=1 capacity=1 overflow=1");
    return 0;
}
