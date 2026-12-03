/* SPDX-License-Identifier: GPL-3.0-only */
/* Minimal allocator used solely for testing the full-forwarding builder. */
#include <windows.h>
#include <stdint.h>
void * WINAPI XMemVirtualAlloc(void *p,SIZE_T n,DWORD t,uint64_t profile,DWORD protection){
    if(p||n!=65536||t!=0x20401000u||profile!=0x283||protection!=0x42404u){
        SetLastError(ERROR_INVALID_PARAMETER);return NULL;
    }
    return VirtualAlloc(NULL,n,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);
}
unsigned WINAPI WhSyntheticOther(void){return 123;}
