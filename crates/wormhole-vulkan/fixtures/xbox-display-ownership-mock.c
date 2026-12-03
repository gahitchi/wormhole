#include <windows.h>
#include <stdint.h>
#include <stdlib.h>
static void *reservation,*address;
static unsigned attempts,allocations,frees;
__declspec(dllexport) void *WINAPI XMemAlloc(SIZE_T bytes,uint64_t attr){
    ++attempts;
    if(attr!=UINT64_C(0x30808000)||bytes!=33423360||reservation) abort();
    if(GetEnvironmentVariableA("WH_TEST_XMEM_FAIL",NULL,0)) return NULL;
    reservation=VirtualAlloc(NULL,bytes+0x200000,MEM_RESERVE,PAGE_NOACCESS);
    if(!reservation) return NULL;
    address=(void *)(((uintptr_t)reservation+0x1fffff)&~(uintptr_t)0x1fffff);
    ++allocations;return address;
}
__declspec(dllexport) void WINAPI XMemFree(void *p,uint64_t attr){
    if(p!=address||!reservation||attr!=UINT64_C(0x30808000))abort();
    if(!VirtualFree(reservation,0,MEM_RELEASE))abort();
    reservation=NULL;address=NULL;++frees;
}
__declspec(dllexport) unsigned WINAPI WhTestCounts(void){
    return attempts|(allocations<<8)|(frees<<16)|(reservation?0x80000000u:0u);
}
