/* SPDX-License-Identifier: GPL-3.0-only */
#include "../../../guest/virtual-memory-route.h"
#include <stdio.h>
#define CHECK(x) do{if(!(x)){fprintf(stderr,"delegate test failed line=%d\n",__LINE__);return 1;}}while(0)
static unsigned calls;
static void * WINAPI allocate(void *p,SIZE_T n,DWORD t,uint64_t profile,DWORD protect){
    if(p||n!=65536||t!=0x20401000u||profile!=0x283||protect!=0x42404u)return NULL;
    calls++;
    return VirtualAlloc(NULL,n,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);
}
static void * WINAPI fail(void *p,SIZE_T n,DWORD t,uint64_t profile,DWORD protect){
    (void)p;(void)n;(void)t;(void)profile;(void)protect;
    SetLastError(ERROR_NOT_ENOUGH_MEMORY);return NULL;
}
static void *foreign;
static void * WINAPI bad(void *p,SIZE_T n,DWORD t,uint64_t profile,DWORD protect){
    (void)p;(void)n;(void)t;(void)profile;(void)protect;return foreign;
}
int main(void){
    static WhVmService s;
    void *base=NULL;
    CHECK(wh_vm_route_delegate(&s,allocate,NULL,65536,0x20401000u,0x283,4,&base)==S_FALSE&&!base&&!calls);
    CHECK(wh_vm_route_delegate(&s,fail,NULL,65536,0x20401000u,0x283,0x42404u,&base)==HRESULT_FROM_WIN32(ERROR_NOT_ENOUGH_MEMORY)&&!base);
    foreign=VirtualAlloc(NULL,131072,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);CHECK(foreign);
    CHECK(wh_vm_route_delegate(&s,bad,NULL,65536,0x20401000u,0x283,0x42404u,&base)==E_ACCESSDENIED&&!base);
    CHECK(VirtualFree(foreign,0,MEM_RELEASE));
    CHECK(wh_vm_route_delegate(&s,allocate,NULL,65536,0x20401000u,0x283,0x42404u,&base)==S_OK&&base&&calls==1);
    uint64_t cookie=0;
    CHECK(wh_vm_provider_acquire(&s,(uintptr_t)base,65536,&cookie)==S_OK);
    CHECK(!wh_vm_route_free(&s,base,0,MEM_RELEASE)&&GetLastError()==ERROR_BUSY);
    CHECK(wh_vm_provider_publish(&s,cookie,65532,0x12345678)==S_OK);
    CHECK(((uint32_t *)base)[16383]==0x12345678&&((uint32_t *)base)[16382]==0);
    CHECK(wh_vm_provider_release(&s,cookie)==S_OK);
    CHECK(wh_vm_route_free(&s,base,0,MEM_RELEASE));
    CHECK(wh_vm_provider_publish(&s,cookie,0,1)==HRESULT_FROM_WIN32(ERROR_NOT_FOUND));
    puts("V07 VIRTUAL DELEGATE PASS actual_call=1 mismatch=1 failure=1 extent=1 busy=1 stale=1");
    return 0;
}
