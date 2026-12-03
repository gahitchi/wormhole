/* SPDX-License-Identifier: GPL-3.0-only */
#include "../../../guest/virtual-lease-registry.h"
#include <assert.h>
#include <stdio.h>
int main(void){
    WhVmRegistry r={0};uint64_t g=0,g2=0,unused=0;
    WhVmLease a={0},b={0},q={0};
    assert(wh_vm_register(&r,0x10000,0x20000,&g)==WH_VM_OK);
    assert(wh_vm_register(&r,0x20000,0x10000,&unused)==WH_VM_BUSY);
    assert(wh_vm_register(&r,0x10001,0x10000,&unused)==WH_VM_INVALID);
    assert(wh_vm_register(&r,UINT64_MAX-65535,65536,&unused)==WH_VM_INVALID);
    assert(wh_vm_acquire(&r,0x20000,0x10000,&a)==WH_VM_OK&&a.generation==g);
    assert(wh_vm_acquire(&r,0x20000,0x20000,&q)==WH_VM_UNKNOWN);
    assert(wh_vm_acquire(&r,0x40000,0x10000,&q)==WH_VM_UNKNOWN);
    assert(wh_vm_acquire(&r,0x10000,0x20000,&b)==WH_VM_OK&&b.id!=a.id);
    assert(wh_vm_begin_retire(&r,0x10000,g)==WH_VM_BUSY);
    assert(wh_vm_release(&r,a.id)==WH_VM_OK);
    assert(wh_vm_release(&r,a.id)==WH_VM_UNKNOWN);
    assert(wh_vm_begin_retire(&r,0x10000,g)==WH_VM_BUSY);
    assert(wh_vm_release(&r,b.id)==WH_VM_OK);
    assert(wh_vm_begin_retire(&r,0x10000,g)==WH_VM_OK);
    assert(wh_vm_acquire(&r,0x10000,0x10000,&q)==WH_VM_BUSY);
    assert(wh_vm_register(&r,0x10000,0x10000,&unused)==WH_VM_BUSY);
    assert(wh_vm_finish_retire(&r,0x10000,g,0)==WH_VM_OK);
    assert(wh_vm_acquire(&r,0x10000,0x10000,&q)==WH_VM_OK);
    assert(wh_vm_release(&r,q.id)==WH_VM_OK);
    assert(wh_vm_begin_retire(&r,0x10000,g)==WH_VM_OK);
    assert(wh_vm_finish_retire(&r,0x10000,g,1)==WH_VM_OK);
    assert(wh_vm_acquire(&r,0x10000,0x10000,&q)==WH_VM_UNKNOWN);
    assert(wh_vm_register(&r,0x10000,0x10000,&g2)==WH_VM_OK&&g2!=g);
    assert(wh_vm_begin_retire(&r,0x10000,g)==WH_VM_UNKNOWN);
    assert(wh_vm_finish_retire(&r,0x10000,g,1)==WH_VM_UNKNOWN);
    assert(wh_vm_release(&r,a.id)==WH_VM_UNKNOWN);
    uint64_t ids[WH_VM_MAX_LEASES];
    for(unsigned i=0;i<WH_VM_MAX_LEASES;i++){
        assert(wh_vm_acquire(&r,0x10000,0x10000,&q)==WH_VM_OK);ids[i]=q.id;
    }
    assert(wh_vm_acquire(&r,0x10000,0x10000,&q)==WH_VM_LIMIT);
    for(unsigned i=0;i<WH_VM_MAX_LEASES;i++)assert(wh_vm_release(&r,ids[i])==WH_VM_OK);
    for(unsigned i=1;i<WH_VM_MAX_ALLOCS;i++)
        assert(wh_vm_register(&r,0x10000+(uint64_t)i*0x10000,0x10000,&unused)==WH_VM_OK);
    assert(wh_vm_register(&r,0x10000+(uint64_t)WH_VM_MAX_ALLOCS*0x10000,0x10000,&unused)==WH_VM_LIMIT);
    r.serial=UINT64_MAX;
    assert(wh_vm_acquire(&r,0x10000,0x10000,&q)==WH_VM_LIMIT);
    assert(wh_vm_begin_retire(&r,0x10000,g2)==WH_VM_OK);
    assert(wh_vm_finish_retire(&r,0x10000,g2,1)==WH_VM_OK);
    assert(wh_vm_register(&r,0x10000,0x10000,&unused)==WH_VM_LIMIT);
    puts("V07 VIRTUAL LEASE REGISTRY PASS generation=1 busy=1 rollback=1 reuse=1 bounds=1 capacity=2 overflow=1");
    return 0;
}
