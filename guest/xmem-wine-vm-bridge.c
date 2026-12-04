/* SPDX-License-Identifier: GPL-3.0-only */
/* Separate custom-Wine candidate. Not a replacement for the accepted
 * cooperative bridge; no leases on stock Wine. */
#include <windows.h>
#include <stdint.h>
#include <wchar.h>
#include <string.h>
typedef void (WINAPI *Slot)(void);
typedef void *(WINAPI *XAlloc)(void *,SIZE_T,DWORD,uint64_t,DWORD);
typedef LONG (WINAPI *VmCall)(ULONG,ULONGLONG,ULONG,ULONG,ULONGLONG *);
typedef ULONG (WINAPI *StatusToError)(LONG);
static INIT_ONCE init=INIT_ONCE_STATIC_INIT;
static HMODULE self,actual;
static XAlloc allocate_actual;
static VmCall vm;
static StatusToError to_error;
static volatile LONG enabled;
#define WH_MAGIC UINT64_C(0x5748564d00000001)
#define WH_NOT_FOUND ((LONG)0xc0000225u)
#define WH_BUSY ((LONG)0x80000011u)
BOOL WINAPI DllMain(HINSTANCE module,DWORD reason,LPVOID reserved){
    (void)reserved;if(reason==DLL_PROCESS_ATTACH)self=module;return TRUE;
}
static BOOL CALLBACK initialize(PINIT_ONCE once,PVOID parameter,PVOID *context){
    (void)once;(void)parameter;(void)context;
    wchar_t path[4096];DWORD n=GetModuleFileNameW(self,path,4096);
    if(!n||n>=4096)return FALSE;
    wchar_t *slash=wcsrchr(path,L'\\');const wchar_t name[]=L"wh_actual_xmem.dll";
    if(!slash||(size_t)(slash-path)+1+sizeof(name)/sizeof(name[0])>4096)return FALSE;
    memcpy(slash+1,name,sizeof(name));
    actual=LoadLibraryExW(path,NULL,LOAD_WITH_ALTERED_SEARCH_PATH);
    if(!actual)return FALSE;
    allocate_actual=(XAlloc)(Slot)GetProcAddress(actual,"XMemVirtualAlloc");
    if(!allocate_actual||GetProcAddress(actual,MAKEINTRESOURCEA(35))!=(FARPROC)(Slot)allocate_actual){
        FreeLibrary(actual);actual=NULL;allocate_actual=NULL;return FALSE;
    }
    HMODULE ntdll=GetModuleHandleW(L"ntdll.dll");
    if(ntdll){
        vm=(VmCall)(Slot)GetProcAddress(ntdll,"wine_wh_vm_control_v1");
        to_error=(StatusToError)(Slot)GetProcAddress(ntdll,"RtlNtStatusToDosError");
    }
    return TRUE;
}
static BOOL ready(void){return InitOnceExecuteOnce(&init,initialize,NULL,NULL);}
static BOOL active(void){return InterlockedCompareExchange(&enabled,0,0)!=0;}
static DWORD error_for(LONG s){
    if(s==WH_NOT_FOUND)return ERROR_NOT_FOUND;
    if(s==WH_BUSY)return ERROR_BUSY;
    return to_error?to_error(s):ERROR_GEN_FAILURE;
}
static HRESULT status_hr(LONG s){
    if(!s)return S_OK;
    DWORD e=error_for(s);return e?HRESULT_FROM_WIN32(e):E_FAIL;
}
/* Existing fixture activation name; custom runtime must negotiate its
 * private ABI. This is not a production admission token. */
HRESULT WINAPI WormholeEnableCooperativeVirtualMemoryV1(void){
    if(!ready()||!vm||!to_error)return HRESULT_FROM_WIN32(ERROR_NOT_SUPPORTED);
    ULONGLONG result=0;
    LONG s=vm(0,0,0,0,&result);
    if(s||result!=WH_MAGIC)return HRESULT_FROM_WIN32(ERROR_NOT_SUPPORTED);
    InterlockedExchange(&enabled,1);return S_OK;
}
void * WINAPI XMemVirtualAlloc(void *requested,SIZE_T bytes,DWORD type,uint64_t profile,DWORD protect){
    DWORD incoming=GetLastError();
    if(!ready()){SetLastError(ERROR_MOD_NOT_FOUND);return NULL;}
    SetLastError(incoming);
    if(requested||bytes!=65536||type!=0x20401000u||profile!=0x283||protect!=0x42404u)
        return allocate_actual(requested,bytes,type,profile,protect);
    /* Explicit per-process opt-in, evaluated only on the exact profile.
     * No loader-lock initialization, no executable patch, no activation
     * on stock Wine. An invalid opt-in must not silently delegate. */
    if(!active()){
        char flag[2]={0};
        SetLastError(ERROR_SUCCESS);
        DWORD len=GetEnvironmentVariableA("WORMHOLE_WINE_VM_ACTIVATE",flag,sizeof(flag));
        DWORD env_error=GetLastError();
        if(!len&&env_error==ERROR_ENVVAR_NOT_FOUND){
            SetLastError(incoming);
            return allocate_actual(requested,bytes,type,profile,protect);
        }
        if(len!=1||flag[0]!='1'){SetLastError(ERROR_INVALID_PARAMETER);return NULL;}
        HRESULT hr=WormholeEnableCooperativeVirtualMemoryV1();
        if(FAILED(hr)){SetLastError(ERROR_NOT_SUPPORTED);return NULL;}
    }
    ULONGLONG result=0;LONG s=vm(1,0,0,0,&result);
    if(s||!result){SetLastError(s?error_for(s):ERROR_INVALID_DATA);return NULL;}
    SetLastError(incoming);return (void *)(uintptr_t)result;
}
HRESULT WINAPI WormholeAcquireVirtualDwordLeaseV1(uint64_t base,uint64_t bytes,uint64_t *cookie){
    if(!active())return HRESULT_FROM_WIN32(ERROR_NOT_FOUND);
    if(!cookie||bytes!=65536)return E_INVALIDARG;
    ULONGLONG result=0;LONG s=vm(2,base,0,0,&result);
    if(!s)*cookie=result;
    return status_hr(s);
}
HRESULT WINAPI WormholeReleaseVirtualDwordLeaseV1(uint64_t cookie){
    return active()?status_hr(vm(3,cookie,0,0,NULL)):HRESULT_FROM_WIN32(ERROR_NOT_FOUND);
}
HRESULT WINAPI WormholePublishVirtualDwordV1(uint64_t cookie,uint64_t offset,uint32_t value){
    if(!active())return HRESULT_FROM_WIN32(ERROR_NOT_FOUND);
    if(offset>UINT32_MAX)return E_INVALIDARG;
    return status_hr(vm(4,cookie,(ULONG)offset,value,NULL));
}
BOOL WINAPI WormholeVirtualFreeV1(void *address,SIZE_T bytes,DWORD type){return VirtualFree(address,bytes,type);}
BOOL WINAPI WormholeVirtualProtectV1(void *address,SIZE_T bytes,DWORD protect,DWORD *old){
    /* Preserve the cooperative API's failure-output contract even if the
     * underlying Win32 implementation updates its output on failure. */
    if(!old)return VirtualProtect(address,bytes,protect,NULL);
    DWORD previous=0;
    BOOL ok=VirtualProtect(address,bytes,protect,&previous);
    if(ok)*old=previous;
    return ok;
}
void * WINAPI WormholeVirtualAllocV1(void *address,SIZE_T bytes,DWORD type,DWORD protect){return VirtualAlloc(address,bytes,type,protect);}
