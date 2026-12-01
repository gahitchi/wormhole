/* SPDX-License-Identifier: GPL-3.0-only */
#include "xmem-backing.h"
#include <string.h>
typedef BOOL (WINAPI *Acquire)(uint64_t,uint64_t,uint64_t *,uint64_t *);
typedef BOOL (WINAPI *AcquireRuns)(uint64_t,uint64_t,WhBackingRun *,uint32_t *,uint64_t *);
typedef void (WINAPI *Slot)(void);
static HRESULT failed(DWORD e){return e?HRESULT_FROM_WIN32(e):E_FAIL;}
static int valid_run(WhBackingRun r){
    return r.address&&r.address%WH_PAGE==0&&r.bytes&&r.bytes%WH_PAGE==0&&r.bytes<=UINT64_MAX-r.address;
}
void wh_backing_release(WhBacking *b){
    if(!b||!b->module)return;
    HMODULE module=b->module;WhReleaseBacking release=b->release;uint64_t cookie=b->cookie;
    memset(b,0,sizeof(*b));release(cookie);FreeLibrary(module);
}
HRESULT wh_backing_acquire(uint64_t base,uint64_t bytes,WhBacking *out){
    if(!out)return E_POINTER;
    if(out->module||!base||base%WH_PAGE||!bytes||bytes%WH_PAGE||bytes/WH_PAGE>WH_MAX_RUNS||bytes>UINT64_MAX-base)return E_INVALIDARG;
    WhBacking b={0};b.base=base;b.bytes=bytes;
    if(!GetModuleHandleExW(0,L"xmem.dll",&b.module))return HRESULT_FROM_WIN32(ERROR_MOD_NOT_FOUND);
    Acquire acquire=(Acquire)(Slot)GetProcAddress(b.module,"TuxBoxAcquirePhysicalBacking");
    AcquireRuns runs=(AcquireRuns)(Slot)GetProcAddress(b.module,"TuxBoxAcquirePhysicalBackingRuns");
    b.release=(WhReleaseBacking)(Slot)GetProcAddress(b.module,"TuxBoxReleasePhysicalBacking");
    if(!acquire||!b.release){FreeLibrary(b.module);return E_NOTIMPL;}
    uint64_t address=0;
    SetLastError(ERROR_SUCCESS);
    if(acquire(base,bytes,&address,&b.cookie)){
        b.count=1;b.runs[0]=(WhBackingRun){address,bytes};
    }else{
        DWORD e=GetLastError();
        if(e!=ERROR_NOT_SUPPORTED||!runs){FreeLibrary(b.module);return failed(e);}
        b.count=bytes/WH_PAGE<8?(uint32_t)(bytes/WH_PAGE):8;
        uint32_t capacity=b.count;
        b.cookie=0;SetLastError(ERROR_SUCCESS);
        if(!runs(base,bytes,b.runs,&b.count,&b.cookie)){
            e=GetLastError();
            if((e!=ERROR_MORE_DATA&&e!=ERROR_INSUFFICIENT_BUFFER)||b.count<=capacity||b.count>bytes/WH_PAGE){
                FreeLibrary(b.module);return failed(e);
            }
            capacity=b.count;b.cookie=0;SetLastError(ERROR_SUCCESS);
            if(!runs(base,bytes,b.runs,&b.count,&b.cookie)){e=GetLastError();FreeLibrary(b.module);return failed(e);}
        }
        if(!b.count||b.count>capacity){wh_backing_release(&b);return E_INVALIDARG;}
    }
    uint64_t total=0;
    for(uint32_t i=0;i<b.count;i++){
        WhBackingRun r=b.runs[i];
        if(!valid_run(r)||r.bytes>bytes-total){wh_backing_release(&b);return E_INVALIDARG;}
        total+=r.bytes;
    }
    if(total!=bytes){wh_backing_release(&b);return E_INVALIDARG;}
    *out=b;return S_OK;
}
HRESULT wh_access_acquire(uint64_t base,uint64_t bytes,WhBacking *out){
    if(!out)return E_POINTER;
    if(out->module||!base||base%WH_PAGE||!bytes||bytes%WH_PAGE||bytes/WH_PAGE>WH_MAX_RUNS||bytes>UINT64_MAX-base)return E_INVALIDARG;
    WhBacking b={0};b.base=base;b.bytes=bytes;
    if(!GetModuleHandleExW(0,L"xmem.dll",&b.module))return HRESULT_FROM_WIN32(ERROR_MOD_NOT_FOUND);
    AcquireRuns access=(AcquireRuns)(Slot)GetProcAddress(b.module,"TuxBoxAcquirePhysicalAccess");
    b.release=(WhReleaseBacking)(Slot)GetProcAddress(b.module,"TuxBoxReleasePhysicalBacking");
    if(!access||!b.release){FreeLibrary(b.module);return E_NOTIMPL;}
    // One entry per page bounds the maximum number of dense or hole runs.
    // Avoid a size-discovery call: the output is already statically bounded.
    uint32_t capacity=(uint32_t)(bytes/WH_PAGE);b.count=capacity;
    SetLastError(ERROR_SUCCESS);
    if(!access(base,bytes,b.runs,&b.count,&b.cookie)){
        DWORD e=GetLastError();FreeLibrary(b.module);return failed(e);
    }
    if(!b.cookie||!b.count||b.count>capacity){wh_backing_release(&b);return E_INVALIDARG;}
    uint64_t total=0;
    for(uint32_t i=0;i<b.count;i++){
        WhBackingRun r=b.runs[i];
        if(!valid_run(r)||r.bytes>bytes-total){wh_backing_release(&b);return E_INVALIDARG;}
        total+=r.bytes;
    }
    if(total!=bytes){wh_backing_release(&b);return E_INVALIDARG;}
    *out=b;return S_OK;
}
HRESULT wh_backing_project(const WhBacking *b,uint64_t address,uint64_t bytes,WhBackingRun *out,uint32_t *count){
    if(!count)return E_POINTER;
    if(!b||!b->module||!bytes||address<b->base||bytes>b->bytes||address-b->base>b->bytes-bytes)return E_INVALIDARG;
    uint64_t start=address-b->base,end=start+bytes,cursor=0;
    WhBackingRun tmp[WH_MAX_RUNS];uint32_t used=0;
    for(uint32_t i=0;i<b->count;i++){
        WhBackingRun r=b->runs[i];uint64_t next=cursor+r.bytes;
        uint64_t lo=start>cursor?start:cursor,hi=end<next?end:next;
        if(lo<hi)tmp[used++]=(WhBackingRun){r.address+lo-cursor,hi-lo};
        cursor=next;
    }
    if(!out||*count<used){*count=used;return HRESULT_FROM_WIN32(ERROR_INSUFFICIENT_BUFFER);}
    memcpy(out,tmp,used*sizeof(*tmp));*count=used;return S_OK;
}

/* The guest process owns these nodes. The lock protects list topology and
 * the callback's access to their lifetime, not the underlying page mappings.
 * Never call XMem, COM or RPC while holding it. */
static SRWLOCK mapping_lock=SRWLOCK_INIT;
static WhMapping *mapping_head;
HRESULT wh_mapping_attach(WhMapping *w,uint64_t base,uint64_t bytes){
    if(!w||!base||base%WH_PAGE||!bytes||bytes%WH_PAGE||bytes>UINT64_MAX-base)return E_INVALIDARG;
    AcquireSRWLockExclusive(&mapping_lock);
    if(w->linked){ReleaseSRWLockExclusive(&mapping_lock);return E_INVALIDARG;}
    w->base=base;w->bytes=bytes;InterlockedExchange(&w->retired,0);
    w->next=mapping_head;mapping_head=w;w->linked=1;
    ReleaseSRWLockExclusive(&mapping_lock);return S_OK;
}
void wh_mapping_detach(WhMapping *w){
    if(!w)return;
    AcquireSRWLockExclusive(&mapping_lock);
    if(w->linked){
        WhMapping **link=&mapping_head;
        while(*link&&*link!=w)link=&(*link)->next;
        if(*link==w)*link=w->next;
        w->next=NULL;w->linked=0;InterlockedExchange(&w->retired,1);
    }
    ReleaseSRWLockExclusive(&mapping_lock);
}
int wh_mapping_live(WhMapping *w){
    if(!w)return 0;
    AcquireSRWLockShared(&mapping_lock);
    int live=w->linked&&!InterlockedCompareExchange(&w->retired,0,0);
    ReleaseSRWLockShared(&mapping_lock);return live;
}
void WINAPI wh_mapping_invalidate(uint64_t base,uint64_t bytes){
    // Invalid notifications must not be interpreted as a harmless interval.
    int malformed=!base||!bytes||bytes>UINT64_MAX-base;
    uint64_t end=malformed?0:base+bytes;
    AcquireSRWLockExclusive(&mapping_lock);
    for(WhMapping *w=mapping_head;w;w=w->next)
        if(malformed||(base<w->base+w->bytes&&w->base<end))InterlockedExchange(&w->retired,1);
    ReleaseSRWLockExclusive(&mapping_lock);
}
