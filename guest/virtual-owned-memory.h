/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_VIRTUAL_OWNED_MEMORY_H
#define WH_VIRTUAL_OWNED_MEMORY_H
#include <windows.h>
#include "virtual-lease-registry.h"
/* Private, cooperative allocation service. All allocation, release, and
 * byte access must use this interface. Not an interposer for VirtualFree,
 * not authorization to access arbitrary process pointers.
 * The owner must prohibit direct OS free/protect/decommit of these ranges. */
typedef struct { SRWLOCK lock; WhVmRegistry registry; } WhVmService;
typedef struct { uint64_t base,bytes,generation; } WhVmOwned;
#define WH_VM_MAX_BYTES (UINT64_C(16)*1024*1024)
static inline HRESULT wh_vm_status(WhVmResult r){
    switch(r){
    case WH_VM_OK:return S_OK;
    case WH_VM_INVALID:return E_INVALIDARG;
    case WH_VM_UNKNOWN:return HRESULT_FROM_WIN32(ERROR_NOT_FOUND);
    case WH_VM_BUSY:return HRESULT_FROM_WIN32(ERROR_BUSY);
    case WH_VM_LIMIT:return E_OUTOFMEMORY;
    default:return E_FAIL;
    }
}
static inline HRESULT wh_vm_owned_allocate(WhVmService *s,uint64_t bytes,WhVmOwned *out){
    if(!s||!out||!bytes||bytes%WH_VM_PAGE||bytes>WH_VM_MAX_BYTES)return E_INVALIDARG;
    AcquireSRWLockExclusive(&s->lock);
    void *base=VirtualAlloc(NULL,(SIZE_T)bytes,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);
    if(!base){DWORD e=GetLastError();ReleaseSRWLockExclusive(&s->lock);return e?HRESULT_FROM_WIN32(e):E_FAIL;}
    uint64_t g=0;WhVmResult r=wh_vm_register(&s->registry,(uintptr_t)base,bytes,&g);
    if(r!=WH_VM_OK){
        BOOL freed=VirtualFree(base,0,MEM_RELEASE);
        ReleaseSRWLockExclusive(&s->lock);return freed?wh_vm_status(r):E_FAIL;
    }
    *out=(WhVmOwned){(uintptr_t)base,bytes,g};
    ReleaseSRWLockExclusive(&s->lock);return S_OK;
}
static inline HRESULT wh_vm_owned_acquire(WhVmService *s,uint64_t base,uint64_t bytes,WhVmLease *out){
    if(!s||!out)return E_INVALIDARG;
    AcquireSRWLockExclusive(&s->lock);
    WhVmResult r=wh_vm_acquire(&s->registry,base,bytes,out);
    ReleaseSRWLockExclusive(&s->lock);return wh_vm_status(r);
}
static inline HRESULT wh_vm_owned_release(WhVmService *s,uint64_t id){
    if(!s)return E_INVALIDARG;
    AcquireSRWLockExclusive(&s->lock);
    WhVmResult r=wh_vm_release(&s->registry,id);
    ReleaseSRWLockExclusive(&s->lock);return wh_vm_status(r);
}
static inline HRESULT wh_vm_owned_free(WhVmService *s,WhVmOwned owned){
    if(!s||!owned.generation||!wh_vm_range(owned.base,owned.bytes))return E_INVALIDARG;
    AcquireSRWLockExclusive(&s->lock);
    WhVmResult r=WH_VM_UNKNOWN;
    for(unsigned i=0;i<WH_VM_MAX_ALLOCS;i++){
        WhVmAllocation *a=&s->registry.allocations[i];
        if(a->base==owned.base&&a->generation==owned.generation){
            r=a->bytes==owned.bytes?wh_vm_begin_retire(&s->registry,owned.base,owned.generation):WH_VM_INVALID;
            break;
        }
    }
    if(r!=WH_VM_OK){ReleaseSRWLockExclusive(&s->lock);return wh_vm_status(r);}
    BOOL freed=VirtualFree((void *)(uintptr_t)owned.base,0,MEM_RELEASE);
    DWORD e=freed?0:GetLastError();
    r=wh_vm_finish_retire(&s->registry,owned.base,owned.generation,freed!=0);
    ReleaseSRWLockExclusive(&s->lock);
    return r!=WH_VM_OK?E_FAIL:freed?S_OK:e?HRESULT_FROM_WIN32(e):E_FAIL;
}
/* Resolve by lease identity, never by a supplied destination pointer.
 * Keep the lock across the bounded CPU publication so that release cannot
 * invalidate the lease or free the allocation during a write.
 * No pointer escapes this operation. */
static inline HRESULT wh_vm_owned_write_dword(WhVmService *s,uint64_t id,uint64_t offset,uint32_t value){
    if(!s||!id||offset%4)return E_INVALIDARG;
    AcquireSRWLockExclusive(&s->lock);
    HRESULT hr=HRESULT_FROM_WIN32(ERROR_NOT_FOUND);
    for(unsigned i=0;i<WH_VM_MAX_LEASES;i++){
        WhVmLease *l=&s->registry.leases[i];
        if(l->id!=id)continue;
        if(l->owner>=WH_VM_MAX_ALLOCS){hr=E_FAIL;break;}
        WhVmAllocation *a=&s->registry.allocations[l->owner];
        if(a->generation!=l->generation||a->retiring||!a->holds){hr=E_FAIL;break;}
        if(l->bytes<4||offset>l->bytes-4){hr=E_INVALIDARG;break;}
        uint32_t *p=(uint32_t *)(uintptr_t)(l->base+offset);
        /* Interlocked publication also supplies a full CPU memory barrier.
         * This does not claim GPU coherence or permit unsynchronized readers. */
        InterlockedExchange((volatile LONG *)p,(LONG)value);
        hr=S_OK;break;
    }
    ReleaseSRWLockExclusive(&s->lock);return hr;
}
#endif
