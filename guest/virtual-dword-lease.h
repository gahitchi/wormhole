/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_VIRTUAL_DWORD_LEASE_H
#define WH_VIRTUAL_DWORD_LEASE_H
#include <windows.h>
#include <stdint.h>
/* Versioned optional allocator contract. The allocator must own the entire
 * requested page and prevent free/decommit/protection changes for the
 * duration of the lease. A cookie never names a later allocation.
 * Publish is synchronous and atomic for one aligned DWORD. No pointer
 * supplied to Publish, and no physical-page write notification implied. */
typedef HRESULT (WINAPI *WhVmAcquireV1)(uint64_t,uint64_t,uint64_t *);
typedef HRESULT (WINAPI *WhVmReleaseV1)(uint64_t);
typedef HRESULT (WINAPI *WhVmPublishV1)(uint64_t,uint64_t,uint32_t);
typedef void (WINAPI *WhVmSlot)(void);
typedef struct {
    HMODULE module;
    WhVmReleaseV1 release;
    WhVmPublishV1 publish;
    uint64_t cookie,base,bytes;
} WhVirtualDwordLease;
static inline HRESULT wh_virtual_dword_acquire(uint64_t base,uint64_t bytes,WhVirtualDwordLease *out){
    if(!out||out->module||!base||base%65536||bytes!=65536||bytes>UINT64_MAX-base)return E_INVALIDARG;
    WhVirtualDwordLease lease={0};
    if(!GetModuleHandleExW(0,L"xmem.dll",&lease.module))return HRESULT_FROM_WIN32(ERROR_MOD_NOT_FOUND);
    WhVmAcquireV1 acquire=(WhVmAcquireV1)(WhVmSlot)GetProcAddress(lease.module,"WormholeAcquireVirtualDwordLeaseV1");
    lease.release=(WhVmReleaseV1)(WhVmSlot)GetProcAddress(lease.module,"WormholeReleaseVirtualDwordLeaseV1");
    lease.publish=(WhVmPublishV1)(WhVmSlot)GetProcAddress(lease.module,"WormholePublishVirtualDwordV1");
    /* An old allocator has no authority for virtual memory. Preserve
     * the original physical lookup failure when the extension is absent. */
    if(!acquire||!lease.release||!lease.publish){FreeLibrary(lease.module);return HRESULT_FROM_WIN32(ERROR_NOT_FOUND);}
    HRESULT hr=acquire(base,bytes,&lease.cookie);
    if(hr!=S_OK||!lease.cookie){FreeLibrary(lease.module);return FAILED(hr)?hr:E_FAIL;}
    lease.base=base;lease.bytes=bytes;*out=lease;return S_OK;
}
static inline HRESULT wh_virtual_dword_release(WhVirtualDwordLease *lease){
    if(!lease||!lease->module)return S_OK;
    HRESULT hr=lease->release(lease->cookie);
    if(hr!=S_OK)return FAILED(hr)?hr:E_FAIL;
    FreeLibrary(lease->module);*lease=(WhVirtualDwordLease){0};return S_OK;
}
static inline HRESULT wh_virtual_dword_publish(const WhVirtualDwordLease *lease,uint64_t offset,uint32_t value){
    if(!lease||!lease->module||!lease->cookie||offset%4||lease->bytes<4||offset>lease->bytes-4)return E_INVALIDARG;
    HRESULT hr=lease->publish(lease->cookie,offset,value);
    return hr==S_OK?S_OK:FAILED(hr)?hr:E_FAIL;
}
#endif
