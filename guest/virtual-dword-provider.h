/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_VIRTUAL_DWORD_PROVIDER_H
#define WH_VIRTUAL_DWORD_PROVIDER_H
#include "virtual-owned-memory.h"
/* Provider-side helpers for the optional ABI. The service must be shared
 * with the authoritative allocator and all its retirement paths. */
static inline HRESULT wh_vm_provider_acquire(WhVmService *s,uint64_t base,uint64_t bytes,uint64_t *cookie){
    if(!cookie||bytes!=WH_VM_PAGE)return E_INVALIDARG;
    WhVmLease lease={0};HRESULT hr=wh_vm_owned_acquire(s,base,bytes,&lease);
    if(hr==S_OK)*cookie=lease.id;
    return hr;
}
static inline HRESULT wh_vm_provider_release(WhVmService *s,uint64_t cookie){
    return wh_vm_owned_release(s,cookie);
}
static inline HRESULT wh_vm_provider_publish(WhVmService *s,uint64_t cookie,uint64_t offset,uint32_t value){
    return wh_vm_owned_write_dword(s,cookie,offset,value);
}
#endif
