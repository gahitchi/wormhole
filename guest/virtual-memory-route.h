/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_VIRTUAL_MEMORY_ROUTE_H
#define WH_VIRTUAL_MEMORY_ROUTE_H
#include "virtual-dword-provider.h"
/* Explicit cooperative Win32 compatibility boundary. Not a hook installer.
 * The embedding allocator must route ALL relevant memory mutators here
 * (or provide equivalent serialization). Do not enable the lease exports
 * when callers can bypass that boundary. */
static inline HRESULT wh_vm_route_xmem_profile(WhVmService *s,void *requested,SIZE_T bytes,
                                               DWORD allocation_type,uint64_t profile,DWORD protect,
                                               void **out){
    if(!s||!out)return E_INVALIDARG;
    if(requested||bytes!=WH_VM_PAGE||allocation_type!=0x20401000u||
       profile!=UINT64_C(0x283)||protect!=0x42404u)return S_FALSE;
    WhVmOwned owned={0};
    HRESULT hr=wh_vm_owned_allocate(s,bytes,&owned);
    if(hr==S_OK)*out=(void *)(uintptr_t)owned.base;
    return hr;
}
/* Lookup only while holding service lock. A wrapped or malformed range
 * must not be forwarded if it could touch managed memory. Zero length
 * includes the addressed byte for whole-allocation operations. */
static inline WhVmAllocation *wh_vm_route_overlap(WhVmService *s,uint64_t base,uint64_t bytes){
    uint64_t n=bytes?bytes:1;
    for(unsigned i=0;i<WH_VM_MAX_ALLOCS;i++){
        WhVmAllocation *a=&s->registry.allocations[i];
        if(!a->generation)continue;
        if(n>UINT64_MAX-base){if(a->base+a->bytes>base)return a;}
        else if(wh_vm_overlap(a->base,a->bytes,base,n))return a;
    }
    return NULL;
}
static inline DWORD wh_vm_route_mutation_error(const WhVmAllocation *a){
    return a->holds||a->retiring?ERROR_BUSY:ERROR_NOT_SUPPORTED;
}
/* Preserve Win32 release semantics: nonzero MEM_RELEASE is invalid.
 * Full release is atomic with lease exclusion; never silently convert a
 * nonzero request to zero. Partial decommit is not supported on managed
 * allocations, even when no lease exists. Unowned calls are forwarded
 * under the same lock, so they cannot race a fresh managed allocation. */
static inline BOOL wh_vm_route_free(WhVmService *s,void *address,SIZE_T bytes,DWORD type){
    if(!s){SetLastError(ERROR_INVALID_PARAMETER);return FALSE;}
    DWORD incoming=GetLastError(),error=incoming;
    BOOL ok=FALSE;
    AcquireSRWLockExclusive(&s->lock);
    WhVmAllocation *a=wh_vm_route_overlap(s,(uintptr_t)address,bytes);
    if(!a){
        SetLastError(incoming);ok=VirtualFree(address,bytes,type);error=GetLastError();
    }else if(type==MEM_RELEASE){
        if(bytes||(uintptr_t)address!=a->base)error=ERROR_INVALID_PARAMETER;
        else{
            uint64_t base=a->base,generation=a->generation;
            WhVmResult r=wh_vm_begin_retire(&s->registry,base,generation);
            if(r!=WH_VM_OK)error=r==WH_VM_BUSY?ERROR_BUSY:ERROR_INVALID_PARAMETER;
            else{
                SetLastError(incoming);ok=VirtualFree(address,0,MEM_RELEASE);error=GetLastError();
                if(wh_vm_finish_retire(&s->registry,base,generation,ok!=0)!=WH_VM_OK){
                    ok=FALSE;error=ERROR_INVALID_DATA;
                }
            }
        }
    }else if(type==MEM_DECOMMIT)error=wh_vm_route_mutation_error(a);
    else error=ERROR_INVALID_PARAMETER;
    ReleaseSRWLockExclusive(&s->lock);
    SetLastError(error);return ok;
}
static inline BOOL wh_vm_route_protect(WhVmService *s,void *address,SIZE_T bytes,DWORD protect,DWORD *old){
    if(!s){SetLastError(ERROR_INVALID_PARAMETER);return FALSE;}
    DWORD incoming=GetLastError(),error=incoming;
    BOOL ok=FALSE;
    AcquireSRWLockExclusive(&s->lock);
    WhVmAllocation *a=wh_vm_route_overlap(s,(uintptr_t)address,bytes);
    if(a)error=wh_vm_route_mutation_error(a);
    else{SetLastError(incoming);ok=VirtualProtect(address,bytes,protect,old);error=GetLastError();}
    ReleaseSRWLockExclusive(&s->lock);SetLastError(error);return ok;
}
static inline void *wh_vm_route_alloc(WhVmService *s,void *address,SIZE_T bytes,DWORD type,DWORD protect){
    if(!s){SetLastError(ERROR_INVALID_PARAMETER);return NULL;}
    DWORD incoming=GetLastError(),error=incoming;
    void *result=NULL;
    AcquireSRWLockExclusive(&s->lock);
    WhVmAllocation *a=address?wh_vm_route_overlap(s,(uintptr_t)address,bytes):NULL;
    if(a)error=wh_vm_route_mutation_error(a);
    else{SetLastError(incoming);result=VirtualAlloc(address,bytes,type,protect);error=GetLastError();}
    ReleaseSRWLockExclusive(&s->lock);SetLastError(error);return result;
}
#endif
