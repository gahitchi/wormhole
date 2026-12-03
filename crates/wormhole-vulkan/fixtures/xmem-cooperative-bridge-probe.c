/* SPDX-License-Identifier: GPL-3.0-only */
#include <windows.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include "bridge-original-exports.h"
typedef void (WINAPI *Slot)(void);
typedef void *(WINAPI *XAlloc)(void *,SIZE_T,DWORD,uint64_t,DWORD);
typedef HRESULT (WINAPI *Enable)(void);
typedef HRESULT (WINAPI *Acquire)(uint64_t,uint64_t,uint64_t *);
typedef HRESULT (WINAPI *Release)(uint64_t);
typedef HRESULT (WINAPI *Publish)(uint64_t,uint64_t,uint32_t);
typedef BOOL (WINAPI *Free)(void *,SIZE_T,DWORD);
typedef BOOL (WINAPI *Protect)(void *,SIZE_T,DWORD,DWORD *);
typedef void *(WINAPI *Alloc)(void *,SIZE_T,DWORD,DWORD);
#define CHECK(x) do{if(!(x)){fprintf(stderr,"cooperative bridge probe failed line=%d error=%lu\n",__LINE__,(unsigned long)GetLastError());return 1;}}while(0)
#define GET(m,n,t) ((t)(Slot)GetProcAddress(m,n))
int main(void){
    HMODULE bridge=LoadLibraryW(L"xmem.dll"),actual=LoadLibraryW(L"wh_actual_xmem.dll");
    CHECK(bridge&&actual&&bridge!=actual);
    unsigned forwarded=0;
    for(unsigned i=0;i<sizeof(original_exports)/sizeof(original_exports[0]);i++){
        const char *n=original_exports[i].name;
        WORD o=(WORD)original_exports[i].ordinal;
        FARPROC p=GetProcAddress(bridge,n),q=GetProcAddress(actual,n);
        CHECK(p&&q&&p==GetProcAddress(bridge,MAKEINTRESOURCEA(o))&&q==GetProcAddress(actual,MAKEINTRESOURCEA(o)));
        if(strcmp(n,"XMemVirtualAlloc")){CHECK(p==q);forwarded++;}
        else CHECK(p!=q);
    }
    XAlloc alloc=GET(bridge,"XMemVirtualAlloc",XAlloc);
    Enable enable=GET(bridge,"WormholeEnableCooperativeVirtualMemoryV1",Enable);
    Acquire acquire=GET(bridge,"WormholeAcquireVirtualDwordLeaseV1",Acquire);
    Release release=GET(bridge,"WormholeReleaseVirtualDwordLeaseV1",Release);
    Publish publish=GET(bridge,"WormholePublishVirtualDwordV1",Publish);
    Free free_mem=GET(bridge,"WormholeVirtualFreeV1",Free);
    Protect protect=GET(bridge,"WormholeVirtualProtectV1",Protect);
    Alloc vmalloc=GET(bridge,"WormholeVirtualAllocV1",Alloc);
    CHECK(alloc&&enable&&acquire&&release&&publish&&free_mem&&protect&&vmalloc);
    void *p=alloc(NULL,65536,0x20401000u,0x283,0x42404u);
    uint64_t lease=0;
    CHECK(p&&acquire((uintptr_t)p,65536,&lease)==HRESULT_FROM_WIN32(ERROR_NOT_FOUND)&&!lease);
    CHECK(VirtualFree(p,0,MEM_RELEASE));
    CHECK(enable()==S_OK&&enable()==S_OK);
    p=alloc(NULL,65536,0x20401000u,0x283,0x42404u);
    CHECK(p&&acquire((uintptr_t)p,65536,&lease)==S_OK&&lease);
    CHECK(!free_mem(p,65536,MEM_RELEASE)&&GetLastError()==ERROR_INVALID_PARAMETER);
    CHECK(!free_mem(p,0,MEM_RELEASE)&&GetLastError()==ERROR_BUSY);
    DWORD old=0xdeadbeef;
    CHECK(!protect(p,4096,PAGE_NOACCESS,&old)&&GetLastError()==ERROR_BUSY&&old==0xdeadbeef);
    CHECK(!vmalloc(p,4096,MEM_COMMIT,PAGE_READONLY)&&GetLastError()==ERROR_BUSY);
    CHECK(!alloc(p,65536,0x20401000u,0x283,0x42404u)&&GetLastError()==ERROR_BUSY);
    CHECK(publish(lease,65532,0x12345678)==S_OK);
    CHECK(((uint32_t *)p)[16383]==0x12345678&&((uint32_t *)p)[16382]==0);
    CHECK(release(lease)==S_OK&&free_mem(p,0,MEM_RELEASE));
    CHECK(publish(lease,0,0)==HRESULT_FROM_WIN32(ERROR_NOT_FOUND));
    MEMORY_BASIC_INFORMATION m={0};
    CHECK(VirtualQuery(p,&m,sizeof(m))==sizeof(m)&&m.State==MEM_FREE);
    void *unowned=vmalloc(NULL,65536,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);
    CHECK(unowned&&acquire((uintptr_t)unowned,65536,&lease)==HRESULT_FROM_WIN32(ERROR_NOT_FOUND));
    CHECK(protect(unowned,4096,PAGE_READONLY,&old)&&old==PAGE_READWRITE);
    CHECK(free_mem(unowned,0,MEM_RELEASE));
    printf("V07 COOPERATIVE XMEM PROBE PASS original=%u forwarded=%u passive=1 active=1 guards=1 released=1\n",
        (unsigned)(sizeof(original_exports)/sizeof(original_exports[0])),forwarded);
    FreeLibrary(bridge);FreeLibrary(actual);return 0;
}
