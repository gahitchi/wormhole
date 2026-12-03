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
#ifdef WH_IMPORT_THUNKS
/* Inspect only the candidate's own known six-byte AMD64 RIP-relative
 * import jump; never call an export of unknown signature. */
static int thunk_matches(HMODULE bridge,FARPROC entry,FARPROC expected){
    unsigned char code[6];
    SIZE_T got=0;
    MEMORY_BASIC_INFORMATION m={0};
    if(VirtualQuery((const void *)(uintptr_t)entry,&m,sizeof(m))!=sizeof(m)||m.AllocationBase!=bridge||
       !ReadProcessMemory(GetCurrentProcess(),(const void *)(uintptr_t)entry,code,sizeof(code),&got)||
       got!=sizeof(code)||code[0]!=0xff||code[1]!=0x25)return 0;
    int32_t disp;memcpy(&disp,code+2,4);
    uintptr_t slot=(uintptr_t)entry+6+(intptr_t)disp;
    if(VirtualQuery((void *)slot,&m,sizeof(m))!=sizeof(m)||m.AllocationBase!=bridge)return 0;
    FARPROC target=NULL;
    return ReadProcessMemory(GetCurrentProcess(),(void *)slot,&target,sizeof(target),&got)&&
           got==sizeof(target)&&target==expected;
}
#endif
int main(void){
    HMODULE actual=LoadLibraryW(L"wh_actual_xmem.dll"),bridge=LoadLibraryW(L"xmem.dll");
    CHECK(bridge&&actual&&bridge!=actual);
    unsigned forwarded=0,unresolved=0,mismatched=0;
    for(unsigned i=0;i<sizeof(original_exports)/sizeof(original_exports[0]);i++){
        const char *n=original_exports[i].name;
        WORD o=(WORD)original_exports[i].ordinal;
        SetLastError(0);FARPROC p=GetProcAddress(bridge,n);DWORD ep=GetLastError();
        SetLastError(0);FARPROC q=GetProcAddress(actual,n);DWORD eq=GetLastError();
        SetLastError(0);FARPROC po=GetProcAddress(bridge,MAKEINTRESOURCEA(o));DWORD epo=GetLastError();
        SetLastError(0);FARPROC qo=GetProcAddress(actual,MAKEINTRESOURCEA(o));DWORD eqo=GetLastError();
        if(!p||!q||p!=po||q!=qo){
            fprintf(stderr,"V07 XMEM RESOLUTION FAIL name=%s ordinal=%u bridge_name=%u bridge_ord=%u actual_name=%u actual_ord=%u errors=%lu,%lu,%lu,%lu\n",
                    n,(unsigned)o,p!=NULL,po!=NULL,q!=NULL,qo!=NULL,(unsigned long)ep,(unsigned long)epo,(unsigned long)eq,(unsigned long)eqo);
            unresolved++;continue;
        }
        int equivalent=0;
        if(strcmp(n,"XMemVirtualAlloc")){
#ifdef WH_IMPORT_THUNKS
            equivalent=thunk_matches(bridge,p,q);
#else
            equivalent=p==q;
#endif
            if(equivalent)forwarded++;
        }else equivalent=p!=q;
        if(!equivalent){
            fprintf(stderr,"V07 XMEM TARGET MISMATCH name=%s ordinal=%u\n",n,(unsigned)o);
            mismatched++;
        }
    }
    if(unresolved||mismatched){
        fprintf(stderr,"V07 XMEM RESOLUTION SUMMARY original=%u forwarded=%u unresolved=%u mismatched=%u\n",
            (unsigned)(sizeof(original_exports)/sizeof(original_exports[0])),forwarded,unresolved,mismatched);
        return 1;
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
