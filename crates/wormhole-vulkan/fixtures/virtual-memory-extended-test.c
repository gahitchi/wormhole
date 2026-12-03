/* SPDX-License-Identifier: GPL-3.0-only */
#include "../../../guest/virtual-memory-extended.h"
#include <stdio.h>
#define CHECK(x) do{if(!(x)){fprintf(stderr,"extended route failed line=%d error=%lu\n",__LINE__,(unsigned long)GetLastError());return 1;}}while(0)
static unsigned calls;
static void * WINAPI alloc2(HANDLE p,void *a,SIZE_T n,ULONG t,ULONG prot,void *params,ULONG count){
    (void)p;(void)a;(void)n;(void)t;(void)prot;(void)params;(void)count;
    calls++;SetLastError(ERROR_RETRY);return NULL;
}
static void * WINAPI map3(HANDLE f,HANDLE p,void *a,ULONG64 o,SIZE_T n,ULONG t,ULONG prot,void *params,ULONG count){
    (void)f;(void)p;(void)a;(void)o;(void)n;(void)t;(void)prot;(void)params;(void)count;
    calls++;SetLastError(ERROR_RETRY);return NULL;
}
static BOOL WINAPI unmap2(HANDLE p,void *a,ULONG flags){
    (void)p;(void)a;(void)flags;calls++;SetLastError(ERROR_RETRY);return FALSE;
}
int main(void){
    static WhVmService s;
    WhVmOwned a={0};WhVmLease l={0};
    CHECK(wh_vm_owned_allocate(&s,65536,&a)==S_OK);
    CHECK(wh_vm_owned_acquire(&s,a.base,65536,&l)==S_OK);
    void *base=(void *)(uintptr_t)a.base;
    HANDLE self=GetCurrentProcess();
    CHECK(!wh_vm_route_alloc2(&s,alloc2,self,base,4096,MEM_COMMIT,PAGE_READONLY,NULL,0)&&GetLastError()==ERROR_BUSY);
    CHECK(!wh_vm_route_map3(&s,map3,NULL,self,base,0,65536,0,PAGE_READWRITE,NULL,0)&&GetLastError()==ERROR_BUSY);
    CHECK(!wh_vm_route_map3(&s,map3,NULL,NULL,base,0,0,0,PAGE_READWRITE,NULL,0)&&GetLastError()==ERROR_BUSY);
    CHECK(!wh_vm_route_unmap(&s,UnmapViewOfFile,(char *)base+4)&&GetLastError()==ERROR_BUSY);
    CHECK(!wh_vm_route_unmap2(&s,unmap2,self,base,0)&&GetLastError()==ERROR_BUSY);
    CHECK(calls==0);
    CHECK(!wh_vm_route_alloc2(&s,alloc2,(HANDLE)(uintptr_t)1,NULL,4096,MEM_RESERVE,PAGE_READWRITE,NULL,0)&&GetLastError()==ERROR_NOT_SUPPORTED);
    CHECK(!wh_vm_route_map3(&s,map3,NULL,(HANDLE)(uintptr_t)1,NULL,0,4096,0,PAGE_READWRITE,NULL,0)&&GetLastError()==ERROR_NOT_SUPPORTED);
    CHECK(!wh_vm_route_unmap2(&s,unmap2,NULL,base,0)&&GetLastError()==ERROR_NOT_SUPPORTED);
    CHECK(calls==0);
    CHECK(!wh_vm_route_alloc2(&s,alloc2,NULL,NULL,4096,MEM_RESERVE,PAGE_READWRITE,NULL,0)&&GetLastError()==ERROR_RETRY);
    CHECK(!wh_vm_route_map3(&s,map3,NULL,self,NULL,0,0,0,PAGE_READWRITE,NULL,0)&&GetLastError()==ERROR_RETRY);
    CHECK(!wh_vm_route_unmap2(&s,unmap2,self,NULL,0)&&GetLastError()==ERROR_RETRY&&calls==3);
    HANDLE file=CreateFileMappingW(INVALID_HANDLE_VALUE,NULL,PAGE_READWRITE,0,65536,NULL);CHECK(file);
    void *view=wh_vm_route_map(&s,MapViewOfFile,file,FILE_MAP_WRITE,0,0,65536);CHECK(view&&view!=base);
    ((uint32_t *)view)[0]=0x12345678;
    CHECK(wh_vm_route_unmap(&s,UnmapViewOfFile,view));CHECK(CloseHandle(file));
    CHECK(wh_vm_owned_write_dword(&s,l.id,4,0xabcdef01)==S_OK);
    CHECK(((uint32_t *)base)[0]==0&&((uint32_t *)base)[1]==0xabcdef01);
    CHECK(wh_vm_owned_release(&s,l.id)==S_OK);
    CHECK(!wh_vm_route_unmap2(&s,unmap2,self,base,0)&&GetLastError()==ERROR_NOT_SUPPORTED&&calls==3);
    CHECK(wh_vm_owned_free(&s,a)==S_OK);
    puts("V07 EXTENDED MEMORY ROUTE PASS busy=5 process=3 delegated=3 mapped=1 guards=1 retired=1");
    return 0;
}
