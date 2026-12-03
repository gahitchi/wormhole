/* SPDX-License-Identifier: GPL-3.0-only */
/* Independent synthetic XMem export fixture. Never install with a title. */
#include "xmem-backing.h"
#include "../../../guest/virtual-dword-provider.h"
static unsigned mode,acquired,released,attempts,access_attempts,notes,note_bytes,note_invalid;
static uint8_t *real_pages;
typedef void (WINAPI *Invalidate)(uint64_t,uint64_t);
static Invalidate callback;
__declspec(dllexport) void WINAPI TuxBoxSetBackingInvalidationCallback(Invalidate cb){callback=cb;}
__declspec(dllexport) void WINAPI fixture_invalidate(void){if(callback)callback(0x10000,65536);}
__declspec(dllexport) void WINAPI fixture_invalidate_disjoint(void){if(callback)callback(0x30000,65536);}
__declspec(dllexport) void * WINAPI fixture_pages(void){
    if(!real_pages)real_pages=VirtualAlloc(NULL,3*65536,MEM_COMMIT|MEM_RESERVE,PAGE_READWRITE);
    return real_pages;
}

static uint64_t next_cookie=1,live_cookie,extra_cookies[8];
__declspec(dllexport) void WINAPI fixture_free_pages(void){int live=live_cookie!=0;for(unsigned i=0;i<8;i++)live|=extra_cookies[i]!=0;if(real_pages&&!live){VirtualFree(real_pages,0,MEM_RELEASE);real_pages=NULL;}}
__declspec(dllexport) void WINAPI fixture_configure(unsigned value){mode=value;attempts=0;}
__declspec(dllexport) unsigned WINAPI fixture_acquired(void){return acquired;}
__declspec(dllexport) unsigned WINAPI fixture_released(void){return released;}
__declspec(dllexport) unsigned WINAPI fixture_attempts(void){return attempts;}
static BOOL hold(uint64_t *cookie){
    if(mode==7){for(unsigned i=0;i<8;i++)if(!extra_cookies[i]){*cookie=extra_cookies[i]=next_cookie++;acquired++;return TRUE;}SetLastError(ERROR_BUSY);return FALSE;}
    if(live_cookie){SetLastError(ERROR_BUSY);return FALSE;}
    *cookie=live_cookie=next_cookie++;acquired++;return TRUE;
}
__declspec(dllexport) BOOL WINAPI TuxBoxAcquirePhysicalBacking(uint64_t address,uint64_t bytes,uint64_t *backing,uint64_t *cookie){
    (void)address;(void)bytes;
    if(mode==0||mode==4){*backing=mode==4?1:UINT64_C(0x100000);return hold(cookie);}
    SetLastError(mode==3?ERROR_NOT_FOUND:ERROR_NOT_SUPPORTED);return FALSE;
}
__declspec(dllexport) BOOL WINAPI TuxBoxAcquirePhysicalBackingRuns(uint64_t address,uint64_t bytes,WhBackingRun *runs,uint32_t *count,uint64_t *cookie){
    (void)address;attempts++;
    uint32_t needed=(uint32_t)(bytes/WH_PAGE);
    if(*count<needed){*count=needed;SetLastError(ERROR_MORE_DATA);return FALSE;}
    *count=needed;
    for(uint32_t i=0;i<needed;i++)runs[i]=(WhBackingRun){UINT64_C(0x200000)+i*WH_PAGE*2,WH_PAGE};
    if(mode==6||mode==7){if(needed!=2||!real_pages){SetLastError(ERROR_INVALID_ADDRESS);return FALSE;}runs[0]=(WhBackingRun){(uint64_t)(uintptr_t)real_pages,WH_PAGE};runs[1]=(WhBackingRun){(uint64_t)(uintptr_t)(real_pages+2*WH_PAGE),WH_PAGE};}
    if(mode==9){if(needed!=1||address!=0x10000||!real_pages){SetLastError(ERROR_NOT_FOUND);return FALSE;}runs[0]=(WhBackingRun){(uint64_t)(uintptr_t)real_pages,WH_PAGE};}
    if(mode==2)runs[needed-1].bytes=WH_PAGE-4;
    if(mode==5)*count=needed+1;
    return hold(cookie);
}
__declspec(dllexport) unsigned WINAPI fixture_access_attempts(void){return access_attempts;}
__declspec(dllexport) unsigned WINAPI fixture_notes(void){return notes;}
__declspec(dllexport) unsigned WINAPI fixture_note_bytes(void){return note_bytes;}
__declspec(dllexport) unsigned WINAPI fixture_note_invalid(void){return note_invalid;}
__declspec(dllexport) void WINAPI TuxBoxNotePhysicalWrite(uint64_t address,uint64_t bytes){
    if(mode==9){if((address!=0x10004&&address!=0x10008)||bytes!=4||acquired==released)note_invalid++;}
    else if(address!=UINT64_C(0x1ffe0)+note_bytes||!bytes||bytes>64-note_bytes||acquired==released)note_invalid++;
    notes++;note_bytes+=(unsigned)bytes;
}
__declspec(dllexport) BOOL WINAPI TuxBoxAcquirePhysicalAccess(uint64_t address,uint64_t bytes,WhBackingRun *runs,uint32_t *count,uint64_t *cookie){
    access_attempts++;
    BOOL ok=TuxBoxAcquirePhysicalBackingRuns(address,bytes,runs,count,cookie);
    if(ok&&mode==8)runs[0].address=0; // legal upstream hole; dense-only consumer must reject
    return ok;
}
__declspec(dllexport) void WINAPI TuxBoxReleasePhysicalBacking(uint64_t cookie){
    if(cookie==live_cookie&&cookie){released++;live_cookie=0;return;}
    for(unsigned i=0;i<8;i++)if(cookie&&extra_cookies[i]==cookie){released++;extra_cookies[i]=0;return;}
}

/* Owned virtual allocations are deliberately not physical mappings. */
static WhVmService virtual_service;
static WhVmOwned virtual_owned;
__declspec(dllexport) HRESULT WINAPI fixture_virtual_allocate(uint64_t *base){
    if(!base||virtual_owned.generation)return E_INVALIDARG;
    HRESULT hr=wh_vm_owned_allocate(&virtual_service,WH_VM_PAGE,&virtual_owned);
    if(hr==S_OK)*base=virtual_owned.base;
    return hr;
}
__declspec(dllexport) HRESULT WINAPI fixture_virtual_free(void){
    HRESULT hr=wh_vm_owned_free(&virtual_service,virtual_owned);
    if(hr==S_OK)virtual_owned=(WhVmOwned){0};
    return hr;
}
__declspec(dllexport) HRESULT WINAPI WormholeAcquireVirtualDwordLeaseV1(uint64_t base,uint64_t bytes,uint64_t *cookie){
    return wh_vm_provider_acquire(&virtual_service,base,bytes,cookie);
}
__declspec(dllexport) HRESULT WINAPI WormholeReleaseVirtualDwordLeaseV1(uint64_t cookie){
    return wh_vm_provider_release(&virtual_service,cookie);
}
__declspec(dllexport) HRESULT WINAPI WormholePublishVirtualDwordV1(uint64_t cookie,uint64_t offset,uint32_t value){
    return wh_vm_provider_publish(&virtual_service,cookie,offset,value);
}
