/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_FENCE_STATE_H
#define WH_FENCE_STATE_H
#include <windows.h>
#include <stdint.h>
#include <string.h>
#include <stddef.h>

/* A single native device/session owns the Vulkan ticket namespace.
 * Shared fences use a real, unnamed Win32 section. Duplicated handles
 * retain the backing independently of COM wrappers. No address or COM
 * pointer is serialized. This version deliberately admits only the
 * originating process and device: no cross-process/adapter interop.
 *
 * Every alias is accessed through this provider's process-local lock,
 * NOT through a lock embedded in independently mapped views. Values
 * are D3D12 fence values (which may rewind), not Vulkan ticket values.
 * Native tickets form a single ordered timeline independent of guest values.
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
    uint64_t value,identity;
    uint32_t head,count;
    uint32_t address_exposed,reserved;
    WhFenceSignal pending[WH_FENCE_PENDING_LIMIT];
} WhFenceState;
_Static_assert(offsetof(WhFenceState,value)%8==0,"fence value alignment");
typedef struct {
    HANDLE section;
    WhFenceState *state;
    WhFenceState local;
} WhFence;
typedef HRESULT (*WhFencePoll)(void *,uint64_t *);
typedef HRESULT (*WhFenceWait)(void *,uint64_t);
#define WH_FENCE_MAGIC UINT64_C(0x574846454e434531)
static SRWLOCK wh_fence_lock=SRWLOCK_INIT;
static uint64_t wh_next_fence_domain,wh_next_fence_identity;
/* Process-local registrations, never pointers in a mapped section.
 * Registration and assignment share the fence lock. A later rewind
 * cannot erase a previously matched signal, even before a worker runs. */
typedef struct WhFenceWaiter {
    struct WhFenceWaiter *next;
    CONDITION_VARIABLE changed;
    uint64_t identity,target,ticket;
    int ready;
} WhFenceWaiter;
static WhFenceWaiter *wh_fence_waiters;
static inline void wh_fence_match_waiters(const WhFenceState *s,uint64_t value,uint64_t ticket){
    WhFenceWaiter **link=&wh_fence_waiters;
    while(*link){
        WhFenceWaiter *w=*link;
        if(w->identity!=s->identity||value<w->target){link=&w->next;continue;}
        *link=w->next;w->next=NULL;w->ticket=ticket;w->ready=1;
        WakeConditionVariable(&w->changed);
    }
}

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
    AcquireSRWLockExclusive(&wh_fence_lock);
    HRESULT hr=shared?wh_fence_domain(d):S_OK;
    uint64_t identity=0;
    if(SUCCEEDED(hr)){
        if(wh_next_fence_identity==UINT64_MAX)hr=E_OUTOFMEMORY;
        else identity=++wh_next_fence_identity;
    }
    WhFenceDomain domain=*d;
    ReleaseSRWLockExclusive(&wh_fence_lock);
    if(FAILED(hr))return hr;
    if(!shared){
        f->state=&f->local;f->state->value=initial;f->state->identity=identity;
        return S_OK;
    }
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
        .pid=domain.pid,.version=4,.value=initial,.identity=identity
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
    int valid=d->id&&s->magic==WH_FENCE_MAGIC&&s->version==4&&s->identity&&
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
        InterlockedExchange64((volatile LONG64 *)&s->value,(LONG64)p->value);
        wh_fence_match_waiters(s,p->value,0);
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
            else{InterlockedExchange64((volatile LONG64 *)&s->value,(LONG64)value);wh_fence_match_waiters(s,value,0);}
        }
    }else{
        uint64_t done=0;
        hr=poll(ctx,&done);
        if(SUCCEEDED(hr)){
            wh_fence_retire(s,done);
            /* This host exposes one ordered native timeline. Reject
             * retrograde ticket insertion instead of inventing an order. */
            if(s->count&&ticket<wh_fence_pending(s,s->count-1)->ticket)hr=E_NOTIMPL;
            else if(ticket<=done){InterlockedExchange64((volatile LONG64 *)&s->value,(LONG64)value);wh_fence_match_waiters(s,value,0);}
            else if(s->count==WH_FENCE_PENDING_LIMIT)hr=E_OUTOFMEMORY;
            else{
                *wh_fence_pending(s,s->count)=(WhFenceSignal){ticket,value};
                ++s->count;
                wh_fence_match_waiters(s,value,ticket);
            }
        }
    }
    ReleaseSRWLockExclusive(&wh_fence_lock);
    return hr;
}
/* Register a completion condition atomically with observing the current
 * value and pending FIFO. Unknown targets sleep without holding the
 * lock or entering RPC. The caller retains the fence until cancellation
 * or completion. A matched pending ticket is never treated as completed. */
static inline HRESULT wh_fence_register_waiter(WhFence *f,WhFencePoll poll,void *ctx,
                                               uint64_t target,WhFenceWaiter *w){
    memset(w,0,sizeof(*w));InitializeConditionVariable(&w->changed);
    AcquireSRWLockExclusive(&wh_fence_lock);
    WhFenceState *s=f->state;
    HRESULT hr=wh_fence_refresh(s,poll,ctx);
    if(SUCCEEDED(hr)){
        w->identity=s->identity;w->target=target;
        if(s->value>=target)w->ready=1;
        else{
            for(uint32_t i=0;i<s->count;i++){
                WhFenceSignal *p=wh_fence_pending(s,i);
                if(p->value>=target){w->ticket=p->ticket;w->ready=1;break;}
            }
        }
        if(!w->ready){w->next=wh_fence_waiters;wh_fence_waiters=w;}
    }
    ReleaseSRWLockExclusive(&wh_fence_lock);
    return hr;
}
static inline void wh_fence_cancel_waiter(WhFenceWaiter *w){
    AcquireSRWLockExclusive(&wh_fence_lock);
    WhFenceWaiter **link=&wh_fence_waiters;
    while(*link&&*link!=w)link=&(*link)->next;
    if(*link){*link=w->next;w->next=NULL;}
    ReleaseSRWLockExclusive(&wh_fence_lock);
}
static inline HRESULT wh_fence_await_assignment(WhFenceWaiter *w,uint64_t *ticket){
    AcquireSRWLockExclusive(&wh_fence_lock);
    while(!w->ready){
        if(!SleepConditionVariableSRW(&w->changed,&wh_fence_lock,INFINITE,0)){
            HRESULT hr=wh_fence_error();
            ReleaseSRWLockExclusive(&wh_fence_lock);
            wh_fence_cancel_waiter(w);return hr;
        }
    }
    *ticket=w->ticket;
    ReleaseSRWLockExclusive(&wh_fence_lock);
    return S_OK;
}
/* Non-registering probe used by the cooperative queue scheduler. Unknown
 * future signals are reported to its deferred FIFO. */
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
/* Exposing the completion address makes lazy-only retirement insufficient.
 * For this compatibility candidate, publish real completed tickets before
 * returning from a signal on an exposed backing. All provider signal and
 * address operations serialize through the scheduler lock. Shared aliases
 * carry this requirement in their common section. Never wait under the
 * backing lock, and never wait for an unsubmitted future value. */
static inline HRESULT wh_fence_flush_address(WhFence *f,WhFenceWait wait,void *ctx,int expose){
    AcquireSRWLockExclusive(&wh_fence_lock);
    WhFenceState *s=f->state;
    if(expose)s->address_exposed=1;
    uint64_t ticket=s->address_exposed&&s->count?wh_fence_pending(s,s->count-1)->ticket:0;
    ReleaseSRWLockExclusive(&wh_fence_lock);
    return wh_fence_finish_wait(f,wait,ctx,ticket);
}
static inline HRESULT wh_fence_signal_addressable(WhFence *f,WhFencePoll poll,WhFenceWait wait,
                                                  void *ctx,uint64_t ticket,uint64_t value){
    HRESULT hr=wh_fence_signal(f,poll,ctx,ticket,value);
    if(SUCCEEDED(hr))hr=wh_fence_flush_address(f,wait,ctx,0);
    return hr;
}
static inline HRESULT wh_fence_get_address(WhFence *f,WhFenceWait wait,void *ctx,
                                            const volatile uint64_t **address){
    if(!address)return E_POINTER;
    *address=NULL;
    HRESULT hr=wh_fence_flush_address(f,wait,ctx,1);
    if(SUCCEEDED(hr))*address=&f->state->value;
    return hr;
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
