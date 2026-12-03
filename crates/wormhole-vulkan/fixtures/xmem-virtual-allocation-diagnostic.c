/* SPDX-License-Identifier: GPL-3.0-only */
/* Isolated diagnostic of the installed XMem virtual allocation profile.
 * No title, graphics device, foreign address or physical allocation required.
 * This is observational: a failed physical lease or nonzero-size release
 * is reported rather than reclassified as success. */
#include <windows.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
typedef void *(WINAPI *Allocate)(void *,SIZE_T,DWORD,uint64_t,DWORD);
typedef struct { uint64_t address,bytes; } Run;
typedef BOOL (WINAPI *Acquire)(uint64_t,uint64_t,Run *,uint32_t *,uint64_t *);
typedef void (WINAPI *Release)(uint64_t);
typedef void (WINAPI *Slot)(void);
static int describe(void *base,const char *phase){
    MEMORY_BASIC_INFORMATION m={0};
    SIZE_T n=VirtualQuery(base,&m,sizeof(m));
    if(n!=sizeof(m)){fprintf(stderr,"V07 VM_QUERY phase=%s failed=%lu\n",phase,(unsigned long)GetLastError());return 0;}
    printf("V07 VM_QUERY phase=%s state=%08lx protect=%08lx type=%08lx extent=%llu allocation_base_matches=%u\n",
           phase,(unsigned long)m.State,(unsigned long)m.Protect,(unsigned long)m.Type,
           (unsigned long long)m.RegionSize,m.AllocationBase==base);
    return 1;
}
int main(void){
    HMODULE xm=LoadLibraryW(L"xmem.dll");
    if(!xm){fprintf(stderr,"XMem load failed=%lu\n",(unsigned long)GetLastError());return 1;}
    Allocate alloc=(Allocate)(Slot)GetProcAddress(xm,"XMemVirtualAlloc");
    Acquire acquire=(Acquire)(Slot)GetProcAddress(xm,"TuxBoxAcquirePhysicalAccess");
    Release release=(Release)(Slot)GetProcAddress(xm,"TuxBoxReleasePhysicalBacking");
    if(!alloc||!acquire||!release){fputs("XMem exports missing\n",stderr);FreeLibrary(xm);return 1;}
    SetLastError(0);
    void *base=alloc(NULL,65536,0x20401000u,UINT64_C(0x283),0x42404u);
    DWORD alloc_error=GetLastError();
    printf("V07 VM_ALLOC success=%u error=%lu page_aligned=%u\n",base!=NULL,(unsigned long)alloc_error,base&&(uintptr_t)base%65536==0);
    if(!base){FreeLibrary(xm);return 1;}
    int rc=0;
    MEMORY_BASIC_INFORMATION m={0};
    if(!describe(base,"allocated")||VirtualQuery(base,&m,sizeof(m))!=sizeof(m)||
       m.State!=MEM_COMMIT||m.Protect!=PAGE_READWRITE||m.AllocationBase!=base||m.RegionSize<65536){
        fputs("Unexpected allocation extent or protection; no memory access attempted\n",stderr);rc=1;goto cleanup;
    }
    memset(base,0xa7,65536);
    Run run={0};uint32_t count=1;uint64_t cookie=0;
    SetLastError(0);
    BOOL acquired=acquire((uintptr_t)base,65536,&run,&count,&cookie);
    DWORD acquire_error=GetLastError();
    printf("V07 VM_PHYSICAL_LEASE success=%u error=%lu runs=%u cookie_present=%u\n",acquired!=0,(unsigned long)acquire_error,(unsigned)count,cookie!=0);
    if(acquired){if(!cookie){fputs("Successful lease without cookie\n",stderr);rc=1;goto cleanup;}release(cookie);}
    /* Reproduce the observed release shape, then use the standard Win32
     * zero-size release if it failed. Never dereference a released address. */
    SetLastError(0);
    BOOL freed=VirtualFree(base,65536,MEM_RELEASE);
    DWORD free_error=GetLastError();
    printf("V07 VM_FREE nonzero_size success=%u error=%lu\n",freed!=0,(unsigned long)free_error);
    if(freed){if(!describe(base,"released_nonzero"))rc=1;base=NULL;}
cleanup:
    if(base){
        SetLastError(0);
        BOOL freed=VirtualFree(base,0,MEM_RELEASE);
        DWORD free_error=GetLastError();
        printf("V07 VM_FREE zero_size success=%u error=%lu\n",freed!=0,(unsigned long)free_error);
        if(!freed||!describe(base,"released_zero"))rc=1;
    }
    FreeLibrary(xm);
    if(!rc)puts("V07 VM_DIAGNOSTIC COMPLETE");
    return rc;
}
