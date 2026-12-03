/* SPDX-License-Identifier: GPL-3.0-only */
#include "../../../guest/virtual-memory-route.h"
#include <stdio.h>
#define CHECK(x) do { if(!(x)){fprintf(stderr,"virtual route failed line %d\n",__LINE__);return 1;} }while(0)
int main(void){
    static WhVmService s;
    void *base=NULL;
    CHECK(wh_vm_route_xmem_profile(&s,NULL,65536,0x20401000u,0x283,0x42404u,&base)==S_OK&&base);
    void *untouched=base;
    CHECK(wh_vm_route_xmem_profile(&s,NULL,65536,0x20401000u,0x283,4,&untouched)==S_FALSE&&untouched==base);
    uint64_t cookie=0;
    CHECK(wh_vm_provider_acquire(&s,(uintptr_t)base,65536,&cookie)==S_OK&&cookie);
    CHECK(!wh_vm_route_free(&s,base,65536,MEM_RELEASE)&&GetLastError()==ERROR_INVALID_PARAMETER);
    CHECK(!wh_vm_route_free(&s,base,0,MEM_RELEASE)&&GetLastError()==ERROR_BUSY);
    CHECK(!wh_vm_route_free(&s,(char *)base+4096,4096,MEM_DECOMMIT)&&GetLastError()==ERROR_BUSY);
    DWORD old=0xdeadbeef;
    CHECK(!wh_vm_route_protect(&s,base,4096,PAGE_NOACCESS,&old)&&GetLastError()==ERROR_BUSY&&old==0xdeadbeef);
    CHECK(!wh_vm_route_alloc(&s,base,4096,MEM_COMMIT,PAGE_READONLY)&&GetLastError()==ERROR_BUSY);
    CHECK(wh_vm_provider_publish(&s,cookie,4,0x12345678)==S_OK);
    CHECK(((uint32_t *)base)[0]==0&&((uint32_t *)base)[1]==0x12345678&&((uint32_t *)base)[2]==0);
    CHECK(wh_vm_provider_release(&s,cookie)==S_OK);
    CHECK(!wh_vm_route_protect(&s,base,4096,PAGE_NOACCESS,&old)&&GetLastError()==ERROR_NOT_SUPPORTED);
    CHECK(!wh_vm_route_free(&s,base,4096,MEM_DECOMMIT)&&GetLastError()==ERROR_NOT_SUPPORTED);
    CHECK(wh_vm_route_free(&s,base,0,MEM_RELEASE));
    CHECK(wh_vm_provider_publish(&s,cookie,4,0)==HRESULT_FROM_WIN32(ERROR_NOT_FOUND));
    MEMORY_BASIC_INFORMATION m={0};
    CHECK(VirtualQuery(base,&m,sizeof(m))==sizeof(m)&&m.State==MEM_FREE);
    void *other=wh_vm_route_alloc(&s,NULL,65536,MEM_COMMIT|MEM_RESERVE,PAGE_READWRITE);
    CHECK(other);
    CHECK(wh_vm_provider_acquire(&s,(uintptr_t)other,65536,&cookie)==HRESULT_FROM_WIN32(ERROR_NOT_FOUND));
    CHECK(wh_vm_route_protect(&s,other,4096,PAGE_READONLY,&old)&&old==PAGE_READWRITE);
    CHECK(wh_vm_route_free(&s,other,0,MEM_RELEASE));
    puts("V07 VIRTUAL ROUTE PASS profile=1 busy=4 invalid_release=1 partial=2 forwarded=3 stale=1");
    return 0;
}
