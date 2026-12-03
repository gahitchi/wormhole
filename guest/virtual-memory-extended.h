/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_VIRTUAL_MEMORY_EXTENDED_H
#define WH_VIRTUAL_MEMORY_EXTENDED_H
#include "virtual-memory-route.h"
/* Explicit caller-side extended memory-operation routing.
 * These are NOT installed hooks. The owner supplies the reviewed OS
 * entry points and must avoid recursively calling this service from them.
 * Opaque extended-parameter arrays are passed through unchanged. We do
 * not claim coverage of remote processes or native Nt* bypasses. */
typedef void *(WINAPI *WhVmAlloc2)(HANDLE,void *,SIZE_T,ULONG,ULONG,void *,ULONG);
typedef void *(WINAPI *WhVmMap)(HANDLE,DWORD,DWORD,DWORD,SIZE_T);
typedef void *(WINAPI *WhVmMap3)(HANDLE,HANDLE,void *,ULONG64,SIZE_T,ULONG,ULONG,void *,ULONG);
typedef BOOL (WINAPI *WhVmUnmap)(const void *);
typedef BOOL (WINAPI *WhVmUnmap2)(HANDLE,void *,ULONG);

/* Only the current process or the documented null/current pseudo-handle
 * forms are admitted. A real current-process handle can be recognized by
 * its process ID. Unknown/remote handles are rejected, not routed through
 * a registry belonging to another address space. */
static inline int wh_vm_current_process(HANDLE process,int allow_null){
    if(!process)return allow_null;
    if(process==GetCurrentProcess())return 1;
    DWORD pid=GetProcessId(process);
    return pid&&pid==GetCurrentProcessId();
}
/* Caller holds the service lock. For zero-length explicit mapping
 * requests, the actual mapped extent may reach the end of the section.
 * Without that extent, conservatively exclude every later owned range. */
static inline WhVmAllocation *wh_vm_extended_overlap(WhVmService *s,const void *base,SIZE_T bytes,int unknown_extent){
    if(!base)return NULL;
    uint64_t start=(uintptr_t)base;
    if(!bytes&&unknown_extent){
        for(unsigned i=0;i<WH_VM_MAX_ALLOCS;i++){
            WhVmAllocation *a=&s->registry.allocations[i];
            if(a->generation&&a->base+a->bytes>start)return a;
        }
        return NULL;
    }
    return wh_vm_route_overlap(s,start,bytes);
}
static inline void *wh_vm_route_alloc2(WhVmService *s,WhVmAlloc2 call,HANDLE process,void *base,
    SIZE_T bytes,ULONG type,ULONG protect,void *params,ULONG count){
    if(!s||!call){SetLastError(ERROR_INVALID_PARAMETER);return NULL;}
    DWORD incoming=GetLastError(),error=incoming;
    if(!wh_vm_current_process(process,1)){SetLastError(ERROR_NOT_SUPPORTED);return NULL;}
    void *result=NULL;
    AcquireSRWLockExclusive(&s->lock);
    WhVmAllocation *a=wh_vm_extended_overlap(s,base,bytes,0);
    if(a)error=wh_vm_route_mutation_error(a);
    else{SetLastError(incoming);result=call(process,base,bytes,type,protect,params,count);error=GetLastError();}
    ReleaseSRWLockExclusive(&s->lock);SetLastError(error);return result;
}
static inline void *wh_vm_route_map(WhVmService *s,WhVmMap call,HANDLE file,DWORD access,DWORD high,DWORD low,SIZE_T bytes){
    if(!s||!call){SetLastError(ERROR_INVALID_PARAMETER);return NULL;}
    DWORD incoming=GetLastError();
    AcquireSRWLockExclusive(&s->lock);
    SetLastError(incoming);
    /* MapViewOfFile has no caller-specified virtual address. The OS
     * chooses a free range while registration and retirement are locked. */
    void *result=call(file,access,high,low,bytes);
    DWORD error=GetLastError();
    ReleaseSRWLockExclusive(&s->lock);SetLastError(error);return result;
}
static inline void *wh_vm_route_map3(WhVmService *s,WhVmMap3 call,HANDLE file,HANDLE process,void *base,
    ULONG64 offset,SIZE_T bytes,ULONG type,ULONG protect,void *params,ULONG count){
    if(!s||!call){SetLastError(ERROR_INVALID_PARAMETER);return NULL;}
    DWORD incoming=GetLastError(),error=incoming;
    if(!wh_vm_current_process(process,1)){SetLastError(ERROR_NOT_SUPPORTED);return NULL;}
    void *result=NULL;
    AcquireSRWLockExclusive(&s->lock);
    WhVmAllocation *a=wh_vm_extended_overlap(s,base,bytes,1);
    if(a)error=wh_vm_route_mutation_error(a);
    else{SetLastError(incoming);result=call(file,process,base,offset,bytes,type,protect,params,count);error=GetLastError();}
    ReleaseSRWLockExclusive(&s->lock);SetLastError(error);return result;
}
static inline BOOL wh_vm_route_unmap(WhVmService *s,WhVmUnmap call,const void *base){
    if(!s||!call){SetLastError(ERROR_INVALID_PARAMETER);return FALSE;}
    DWORD incoming=GetLastError(),error=incoming;BOOL result=FALSE;
    AcquireSRWLockExclusive(&s->lock);
    WhVmAllocation *a=wh_vm_extended_overlap(s,base,0,0);
    if(a)error=wh_vm_route_mutation_error(a);
    else{SetLastError(incoming);result=call(base);error=GetLastError();}
    ReleaseSRWLockExclusive(&s->lock);SetLastError(error);return result;
}
static inline BOOL wh_vm_route_unmap2(WhVmService *s,WhVmUnmap2 call,HANDLE process,void *base,ULONG flags){
    if(!s||!call){SetLastError(ERROR_INVALID_PARAMETER);return FALSE;}
    DWORD incoming=GetLastError(),error=incoming;BOOL result=FALSE;
    if(!wh_vm_current_process(process,0)){SetLastError(ERROR_NOT_SUPPORTED);return FALSE;}
    AcquireSRWLockExclusive(&s->lock);
    WhVmAllocation *a=wh_vm_extended_overlap(s,base,0,0);
    if(a)error=wh_vm_route_mutation_error(a);
    else{SetLastError(incoming);result=call(process,base,flags);error=GetLastError();}
    ReleaseSRWLockExclusive(&s->lock);SetLastError(error);return result;
}
#endif
