/* SPDX-License-Identifier: GPL-3.0-only */
/* Isolated actual-XMem bridge fixture, never a production replacement.
 * No interception, DLL injection or title inputs. The cooperative test
 * caller uses the mediated release function exclusively. */
#include "../../../guest/virtual-memory-route.h"
#include <wchar.h>
#include <stdio.h>
#include <string.h>
typedef void (WINAPI *Slot)(void);
typedef void (WINAPI *Invalidate)(uint64_t,uint64_t);
typedef void (WINAPI *SetInvalidation)(Invalidate);
typedef struct {uint64_t address,bytes;} Run;
typedef BOOL (WINAPI *PhysicalAccess)(uint64_t,uint64_t,Run *,uint32_t *,uint64_t *);
typedef void (WINAPI *PhysicalRelease)(uint64_t);
static WhVmService service;
static INIT_ONCE init=INIT_ONCE_STATIC_INIT;
static HMODULE actual;
static WhVmXmemAllocate allocate_actual;
static SetInvalidation invalidate_actual;
static PhysicalAccess access_actual;
static PhysicalRelease release_actual;
static void *owned;
static BOOL CALLBACK initialize(PINIT_ONCE once,PVOID parameter,PVOID *context){
    (void)once;(void)parameter;(void)context;
    wchar_t path[4096];
    DWORD n=GetModuleFileNameW(NULL,path,4096);
    if(!n||n>=4096)return FALSE;
    wchar_t *slash=wcsrchr(path,L'\\');
    const wchar_t name[]=L"wh_actual_xmem.dll";
    if(!slash||(size_t)(slash-path)+1+sizeof(name)/sizeof(name[0])>4096)return FALSE;
    memcpy(slash+1,name,sizeof(name));
    actual=LoadLibraryExW(path,NULL,LOAD_WITH_ALTERED_SEARCH_PATH);
    if(!actual)return FALSE;
    allocate_actual=(WhVmXmemAllocate)(Slot)GetProcAddress(actual,"XMemVirtualAlloc");
    invalidate_actual=(SetInvalidation)(Slot)GetProcAddress(actual,"TuxBoxSetBackingInvalidationCallback");
    access_actual=(PhysicalAccess)(Slot)GetProcAddress(actual,"TuxBoxAcquirePhysicalAccess");
    release_actual=(PhysicalRelease)(Slot)GetProcAddress(actual,"TuxBoxReleasePhysicalBacking");
    if(!allocate_actual||!invalidate_actual||!access_actual||!release_actual){
        FreeLibrary(actual);actual=NULL;return FALSE;
    }
    return TRUE;
}
static BOOL ready(void){return InitOnceExecuteOnce(&init,initialize,NULL,NULL);}
__declspec(dllexport) void WINAPI TuxBoxSetBackingInvalidationCallback(Invalidate cb){
    if(ready())invalidate_actual(cb);
}
__declspec(dllexport) BOOL WINAPI TuxBoxAcquirePhysicalAccess(uint64_t a,uint64_t n,Run *runs,uint32_t *count,uint64_t *cookie){
    if(!ready()){SetLastError(ERROR_MOD_NOT_FOUND);return FALSE;}
    return access_actual(a,n,runs,count,cookie);
}
__declspec(dllexport) void WINAPI TuxBoxReleasePhysicalBacking(uint64_t cookie){
    if(ready())release_actual(cookie);
}
__declspec(dllexport) HRESULT WINAPI fixture_virtual_allocate(uint64_t *base){
    if(!base||owned)return E_INVALIDARG;
    if(!ready())return HRESULT_FROM_WIN32(ERROR_MOD_NOT_FOUND);
    HRESULT hr=wh_vm_route_delegate(&service,allocate_actual,NULL,65536,0x20401000u,0x283,0x42404u,&owned);
    if(hr==S_OK){
        *base=(uintptr_t)owned;
        puts("V07 ACTUAL XMEM VIRTUAL DELEGATE PASS bytes=65536");
    }
    return hr;
}
__declspec(dllexport) HRESULT WINAPI fixture_virtual_free(void){
    if(!owned)return E_INVALIDARG;
    if(!wh_vm_route_free(&service,owned,0,MEM_RELEASE)){
        DWORD e=GetLastError();return e?HRESULT_FROM_WIN32(e):E_FAIL;
    }
    owned=NULL;return S_OK;
}
__declspec(dllexport) HRESULT WINAPI WormholeAcquireVirtualDwordLeaseV1(uint64_t base,uint64_t bytes,uint64_t *cookie){
    return wh_vm_provider_acquire(&service,base,bytes,cookie);
}
__declspec(dllexport) HRESULT WINAPI WormholeReleaseVirtualDwordLeaseV1(uint64_t cookie){
    return wh_vm_provider_release(&service,cookie);
}
__declspec(dllexport) HRESULT WINAPI WormholePublishVirtualDwordV1(uint64_t cookie,uint64_t offset,uint32_t value){
    return wh_vm_provider_publish(&service,cookie,offset,value);
}
