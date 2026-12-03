/* SPDX-License-Identifier: GPL-3.0-only */
/* Full named/ordinal forwarding candidate for a cooperating caller.
 * Activation does not install hooks or certify arbitrary process coverage.
 * Do not enable for a caller with unmediated memory mutation paths. */
#include "virtual-memory-route.h"
#include <wchar.h>
#include <string.h>
typedef void (WINAPI *Slot)(void);
static WhVmService service;
static INIT_ONCE init=INIT_ONCE_STATIC_INIT;
static HMODULE self,actual;
static WhVmXmemAllocate allocate_actual;
static volatile LONG enabled;
BOOL WINAPI DllMain(HINSTANCE module,DWORD reason,LPVOID reserved){
    (void)reserved;
    if(reason==DLL_PROCESS_ATTACH)self=module;
    return TRUE;
}
static BOOL CALLBACK initialize(PINIT_ONCE once,PVOID parameter,PVOID *context){
    (void)once;(void)parameter;(void)context;
    wchar_t path[4096];
    DWORD n=GetModuleFileNameW(self,path,4096);
    if(!n||n>=4096)return FALSE;
    wchar_t *slash=wcsrchr(path,L'\\');
    const wchar_t name[]=L"wh_actual_xmem.dll";
    if(!slash||(size_t)(slash-path)+1+sizeof(name)/sizeof(name[0])>4096)return FALSE;
    memcpy(slash+1,name,sizeof(name));
    actual=LoadLibraryExW(path,NULL,LOAD_WITH_ALTERED_SEARCH_PATH);
    if(!actual)return FALSE;
    allocate_actual=(WhVmXmemAllocate)(Slot)GetProcAddress(actual,"XMemVirtualAlloc");
    if(!allocate_actual||GetProcAddress(actual,MAKEINTRESOURCEA(35))!=(FARPROC)(Slot)allocate_actual){
        FreeLibrary(actual);actual=NULL;allocate_actual=NULL;return FALSE;
    }
    return TRUE;
}
static BOOL ready(void){return InitOnceExecuteOnce(&init,initialize,NULL,NULL);}
static BOOL active(void){return InterlockedCompareExchange(&enabled,0,0)!=0;}
/* Explicit, irreversible opt-in for a reviewed cooperative caller. This
 * function cannot prove that the caller actually routes all mutations. */
HRESULT WINAPI WormholeEnableCooperativeVirtualMemoryV1(void){
    if(!ready())return HRESULT_FROM_WIN32(ERROR_MOD_NOT_FOUND);
    InterlockedExchange(&enabled,1);return S_OK;
}
void * WINAPI XMemVirtualAlloc(void *requested,SIZE_T bytes,DWORD type,uint64_t profile,DWORD protect){
    DWORD incoming=GetLastError();
    if(!ready()){SetLastError(ERROR_MOD_NOT_FOUND);return NULL;}
    SetLastError(incoming);
    if(!active())return allocate_actual(requested,bytes,type,profile,protect);
    void *out=NULL;
    HRESULT hr=wh_vm_route_delegate(&service,allocate_actual,requested,bytes,type,profile,protect,&out);
    if(hr==S_OK)return out;
    if(hr!=S_FALSE){
        SetLastError(HRESULT_FACILITY(hr)==FACILITY_WIN32?HRESULT_CODE(hr):
                     hr==E_OUTOFMEMORY?ERROR_NOT_ENOUGH_MEMORY:ERROR_INVALID_DATA);
        return NULL;
    }
    /* Preserve other XMem allocation profiles unless they would alter
     * an owned reservation. Serialize with publication and retirement. */
    AcquireSRWLockExclusive(&service.lock);
    if(requested&&wh_vm_route_overlap(&service,(uintptr_t)requested,bytes)){
        ReleaseSRWLockExclusive(&service.lock);SetLastError(ERROR_BUSY);return NULL;
    }
    SetLastError(incoming);
    out=allocate_actual(requested,bytes,type,profile,protect);
    DWORD error=GetLastError();
    ReleaseSRWLockExclusive(&service.lock);SetLastError(error);return out;
}
HRESULT WINAPI WormholeAcquireVirtualDwordLeaseV1(uint64_t base,uint64_t bytes,uint64_t *cookie){
    if(!active())return HRESULT_FROM_WIN32(ERROR_NOT_FOUND);
    return wh_vm_provider_acquire(&service,base,bytes,cookie);
}
HRESULT WINAPI WormholeReleaseVirtualDwordLeaseV1(uint64_t cookie){
    if(!active())return HRESULT_FROM_WIN32(ERROR_NOT_FOUND);
    return wh_vm_provider_release(&service,cookie);
}
HRESULT WINAPI WormholePublishVirtualDwordV1(uint64_t cookie,uint64_t offset,uint32_t value){
    if(!active())return HRESULT_FROM_WIN32(ERROR_NOT_FOUND);
    return wh_vm_provider_publish(&service,cookie,offset,value);
}
BOOL WINAPI WormholeVirtualFreeV1(void *address,SIZE_T bytes,DWORD type){
    return wh_vm_route_free(&service,address,bytes,type);
}
BOOL WINAPI WormholeVirtualProtectV1(void *address,SIZE_T bytes,DWORD protect,DWORD *old){
    return wh_vm_route_protect(&service,address,bytes,protect,old);
}
void * WINAPI WormholeVirtualAllocV1(void *address,SIZE_T bytes,DWORD type,DWORD protect){
    return wh_vm_route_alloc(&service,address,bytes,type,protect);
}
