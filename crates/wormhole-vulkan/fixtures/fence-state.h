/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_FENCE_STATE_H
#define WH_FENCE_STATE_H
#include <windows.h>
#include <stdint.h>
#include <string.h>

/* A single native device/session owns the Vulkan ticket namespace.
 * Shared fences use a real, unnamed Win32 section. Duplicated handles
 * retain the backing independently of COM wrappers. No address or COM
 * pointer is serialized. This version deliberately admits only the
 * originating process and device: no cross-process/adapter interop.
 *
 * Every alias is accessed through this provider's process-local lock,
 * NOT through a lock embedded in independently mapped views. Values
 * are D3D12 fence values (which may rewind), not Vulkan ticket values.
 * The existing host supports one in-flight batch and a monotonic ticket.
 */
typedef struct {
    uint64_t id, started;
    DWORD pid;
} WhFenceDomain;
/* Pointer-free bounded FIFO, shared by every mapping of the section.
 * The order is native ticket order, not guest fence value order. */
#define WH_FENCE_PENDING_LIMIT 64u
typedef struct { uint64_t ticket,value; } WhFenceSignal;
typedef struct {
    uint64_t magic, domain, started;
    DWORD pid, version;
    uint64_t value;
    uint32_t head,count;
    WhFenceSignal pending[WH_FENCE_PENDING_LIMIT];
} WhFenceState;
typedef struct {
    HANDLE section;
    WhFenceState *state;
    WhFenceState local;
} WhFence;
typedef HRESULT (*WhFencePoll)(void *,uint64_t *);
typedef HRESULT (*WhFenceWait)(void *,uint64_t);
#define WH_FENCE_MAGIC UINT64_C(0x574846454e434531)
static SRWLOCK wh_fence_lock=SRWLOCK_INIT;
static uint64_t wh_next_fence_domain;

static inline HRESULT wh_fence_error(void){
    DWORD err=GetLastError();
    return err?HRESULT_FROM_WIN32(err):E_FAIL;
}
/* Called under the lock. Never recycle domain identities in this module. */
static inline HRESULT wh_fence_domain(WhFenceDomain *d){
    if(d->id)return S_OK;
    FILETIME start,exit,kernel,user;
    if(!GetProcessTimes(GetCurrentProcess(),&start,&exit,&kernel,&user))
        return wh_fence_error();
    if(wh_next_fence_domain==UINT64_MAX)return E_OUTOFMEMORY;
    d->id=++wh_next_fence_domain;
    d->started=((uint64_t)start.dwHighDateTime<<32)|start.dwLowDateTime;
    d->pid=GetCurrentProcessId();
    return S_OK;
}
static inline void wh_fence_destroy(WhFence *f){
    if(f->section){
        if(f->state)UnmapViewOfFile(f->state);
        CloseHandle(f->section);
    }
    memset(f,0,sizeof(*f));
}
static inline HRESULT wh_fence_create(WhFence *f,WhFenceDomain *d,
                                     uint64_t initial,int shared){
    memset(f,0,sizeof(*f));
    if(!shared){
        f->state=&f->local;
        f->state->value=initial;
        return S_OK;
    }
    AcquireSRWLockExclusive(&wh_fence_lock);
    HRESULT hr=wh_fence_domain(d);
    WhFenceDomain domain=*d;
    ReleaseSRWLockExclusive(&wh_fence_lock);
    if(FAILED(hr))return hr;
    f->section=CreateFileMappingW(INVALID_HANDLE_VALUE,NULL,PAGE_READWRITE,
                                 0,(DWORD)sizeof(WhFenceState),NULL);
    if(!f->section)return wh_fence_error();
    f->state=MapViewOfFile(f->section,FILE_MAP_READ|FILE_MAP_WRITE,0,0,sizeof(WhFenceState));
    if(!f->state){
        hr=wh_fence_error();
        wh_fence_destroy(f);
        return hr;
    }
    *f->state=(WhFenceState){
        .magic=WH_FENCE_MAGIC,.domain=domain.id,.started=domain.started,
        .pid=domain.pid,.version=2,.value=initial
    };
    return S_OK;
}
/* Internal unnamed-handle contract. The caller owns the returned handle.
 * Public Xbox export/open slots require separately verified ABI evidence. */
static inline HRESULT wh_fence_export(const WhFence *f,HANDLE *out){
    if(!out)return E_POINTER;
    *out=NULL;
    if(!f->section)return E_INVALIDARG;
    HANDLE copy=NULL;
    if(!DuplicateHandle(GetCurrentProcess(),f->section,GetCurrentProcess(),
                        &copy,0,FALSE,DUPLICATE_SAME_ACCESS))
        return wh_fence_error();
    *out=copy;
    return S_OK;
}
static inline HRESULT wh_fence_open(WhFence *f,const WhFenceDomain *d,HANDLE handle){
    memset(f,0,sizeof(*f));
    if(!handle||handle==INVALID_HANDLE_VALUE)return E_INVALIDARG;
    if(!DuplicateHandle(GetCurrentProcess(),handle,GetCurrentProcess(),
                        &f->section,0,FALSE,DUPLICATE_SAME_ACCESS))
        return wh_fence_error();
    f->state=MapViewOfFile(f->section,FILE_MAP_READ|FILE_MAP_WRITE,0,0,sizeof(WhFenceState));
    if(!f->state){
        HRESULT hr=wh_fence_error();
        wh_fence_destroy(f);
        return hr;
    }
    AcquireSRWLockShared(&wh_fence_lock);
    const WhFenceState *s=f->state;
    /* This is an ownership/domain check, not an authentication boundary
       against a malicious caller already controlling this process. */
    int valid=d->id&&s->magic==WH_FENCE_MAGIC&&s->version==2&&
        s->head<WH_FENCE_PENDING_LIMIT&&s->count<=WH_FENCE_PENDING_LIMIT&&
        s->domain==d->id&&s->pid==d->pid&&s->started==d->started;
    ReleaseSRWLockShared(&wh_fence_lock);
    if(!valid){wh_fence_destroy(f);return E_INVALIDARG;}
    return S_OK;
}
/* Lock held. A native completed ticket retires the ordered prefix.
 * Rewinds and repeated tickets are legal; the last retired signal wins. */
static inline WhFenceSignal *wh_fence_pending(WhFenceState *s,uint32_t offset){
    return &s->pending[(s->head+offset)%WH_FENCE_PENDING_LIMIT];
}
static inline void wh_fence_retire(WhFenceState *s,uint64_t done){
    while(s->count){
        WhFenceSignal *p=wh_fence_pending(s,0);
        if(p->ticket>done)break;
        s->value=p->value;
        *p=(WhFenceSignal){0};
        s->head=(s->head+1)%WH_FENCE_PENDING_LIMIT;
        --s->count;
    }
}
static inline HRESULT wh_fence_refresh(WhFenceState *s,WhFencePoll poll,void *ctx){
    if(!s->count)return S_OK;
    uint64_t done=0;
    HRESULT hr=poll(ctx,&done);
    if(SUCCEEDED(hr))wh_fence_retire(s,done);
    return hr;
}
static inline HRESULT wh_fence_completed(WhFence *f,WhFencePoll poll,void *ctx,uint64_t *value){
    if(!value)return E_POINTER;
    AcquireSRWLockExclusive(&wh_fence_lock);
    HRESULT hr=wh_fence_refresh(f->state,poll,ctx);
    if(SUCCEEDED(hr))*value=f->state->value;
    ReleaseSRWLockExclusive(&wh_fence_lock);
    return hr;
}
static inline HRESULT wh_fence_signal(WhFence *f,WhFencePoll poll,void *ctx,
                                     uint64_t ticket,uint64_t value){
    AcquireSRWLockExclusive(&wh_fence_lock);
    WhFenceState *s=f->state;
    HRESULT hr=S_OK;
    if(!ticket){
        hr=wh_fence_refresh(s,poll,ctx);
        /* CPU versus pending GPU ordering is a separate scheduling gate. */
        if(SUCCEEDED(hr)){
            if(s->count)hr=E_NOTIMPL;
            else s->value=value;
        }
    }else{
        uint64_t done=0;
        hr=poll(ctx,&done);
        if(SUCCEEDED(hr)){
            wh_fence_retire(s,done);
            /* This host exposes one ordered native timeline. Reject
             * retrograde ticket insertion instead of inventing an order. */
            if(s->count&&ticket<wh_fence_pending(s,s->count-1)->ticket)hr=E_NOTIMPL;
            else if(ticket<=done)s->value=value;
            else if(s->count==WH_FENCE_PENDING_LIMIT)hr=E_OUTOFMEMORY;
            else{
                *wh_fence_pending(s,s->count)=(WhFenceSignal){ticket,value};
                ++s->count;
            }
        }
    }
    ReleaseSRWLockExclusive(&wh_fence_lock);
    return hr;
}
/* Snapshot a satisfied condition or a real pending GPU ticket. Unknown
 * future signals are deliberately not admitted by this scheduling model. */
static inline HRESULT wh_fence_prepare_wait(WhFence *f,WhFencePoll poll,
                    void *ctx,uint64_t target,uint64_t *ticket){
    *ticket=0;
    AcquireSRWLockExclusive(&wh_fence_lock);
    WhFenceState *s=f->state;
    HRESULT hr=wh_fence_refresh(s,poll,ctx);
    if(SUCCEEDED(hr)&&s->value<target){
        /* Choose the first queued signal satisfying the target, even
         * when a later queued value rewinds below it. */
        for(uint32_t i=0;i<s->count;i++){
            WhFenceSignal *p=wh_fence_pending(s,i);
            if(p->value>=target){*ticket=p->ticket;break;}
        }
        if(!*ticket)hr=E_NOTIMPL;
    }
    ReleaseSRWLockExclusive(&wh_fence_lock);
    return hr;
}
/* Caller retains the backing and context until the native wait finishes.
 * A later alias can publish the ticket and rewind the guest value while
 * this wait is in progress; never overwrite that newer signal. */
static inline HRESULT wh_fence_finish_wait(WhFence *f,WhFenceWait wait,
                                           void *ctx,uint64_t ticket){
    if(!ticket)return S_OK;
    HRESULT hr=wait(ctx,ticket);
    if(FAILED(hr))return hr;
    AcquireSRWLockExclusive(&wh_fence_lock);
    WhFenceState *s=f->state;
    wh_fence_retire(s,ticket);
    ReleaseSRWLockExclusive(&wh_fence_lock);
    return S_OK;
}
static inline HRESULT wh_fence_on_completion(WhFence *f,WhFencePoll poll,
                    WhFenceWait wait,void *ctx,uint64_t target,HANDLE event){
    uint64_t ticket;
    HRESULT hr=wh_fence_prepare_wait(f,poll,ctx,target,&ticket);
    if(FAILED(hr))return hr;
    /* Nonblocking event registration belongs to the provider, which owns
       the reference to the fence, native session, and worker module. */
    if(ticket&&event)return E_NOTIMPL;
    hr=wh_fence_finish_wait(f,wait,ctx,ticket);
    if(FAILED(hr))return hr;
    if(event&&!SetEvent(event))return wh_fence_error();
    return S_OK;
}
#endif
