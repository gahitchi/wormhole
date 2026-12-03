/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_VIRTUAL_LEASE_REGISTRY_H
#define WH_VIRTUAL_LEASE_REGISTRY_H
#include <stdint.h>
#include <stddef.h>
/* Allocator-side bookkeeping only. Every operation requires the same
 * provider lock. Register exclusively from a successful owned allocation,
 * before exposing the pointer. All free/decommit/protection paths affecting
 * admitted ranges must cooperate; querying a process address is NOT proof
 * of ownership. No guest memory accesses or platform calls in this module.
 * A retiring allocation cannot issue leases or be replaced. */
#define WH_VM_MAX_ALLOCS 128u
#define WH_VM_MAX_LEASES 256u
#define WH_VM_PAGE UINT64_C(65536)
typedef struct { uint64_t base,bytes,generation; unsigned holds,retiring; } WhVmAllocation;
typedef struct { uint64_t id,generation,base,bytes; unsigned owner; } WhVmLease;
typedef struct {
    uint64_t serial;
    WhVmAllocation allocations[WH_VM_MAX_ALLOCS];
    WhVmLease leases[WH_VM_MAX_LEASES];
} WhVmRegistry;
typedef enum { WH_VM_OK,WH_VM_INVALID,WH_VM_UNKNOWN,WH_VM_BUSY,WH_VM_LIMIT } WhVmResult;
static inline int wh_vm_range(uint64_t base,uint64_t bytes){
    return base&&bytes&&!(base%WH_VM_PAGE)&&!(bytes%WH_VM_PAGE)&&bytes<=UINT64_MAX-base;
}
static inline int wh_vm_overlap(uint64_t a,uint64_t n,uint64_t b,uint64_t m){
    return a<b+m&&b<a+n;
}
static inline WhVmResult wh_vm_register(WhVmRegistry *r,uint64_t base,uint64_t bytes,uint64_t *generation){
    if(!r||!generation||!wh_vm_range(base,bytes))return WH_VM_INVALID;
    unsigned slot=WH_VM_MAX_ALLOCS;
    for(unsigned i=0;i<WH_VM_MAX_ALLOCS;i++){
        WhVmAllocation *a=&r->allocations[i];
        if(!a->generation){if(slot==WH_VM_MAX_ALLOCS)slot=i;continue;}
        if(wh_vm_overlap(a->base,a->bytes,base,bytes))return WH_VM_BUSY;
    }
    if(slot==WH_VM_MAX_ALLOCS||r->serial==UINT64_MAX)return WH_VM_LIMIT;
    uint64_t g=++r->serial;
    r->allocations[slot]=(WhVmAllocation){base,bytes,g,0,0};
    *generation=g;return WH_VM_OK;
}
static inline WhVmResult wh_vm_acquire(WhVmRegistry *r,uint64_t base,uint64_t bytes,WhVmLease *out){
    if(!r||!out||!wh_vm_range(base,bytes))return WH_VM_INVALID;
    unsigned owner=WH_VM_MAX_ALLOCS;
    for(unsigned i=0;i<WH_VM_MAX_ALLOCS;i++){
        WhVmAllocation *a=&r->allocations[i];
        if(a->generation&&base>=a->base&&bytes<=a->bytes&&base-a->base<=a->bytes-bytes){
            if(a->retiring)return WH_VM_BUSY;
            owner=i;break;
        }
    }
    if(owner==WH_VM_MAX_ALLOCS)return WH_VM_UNKNOWN;
    unsigned slot=0;
    while(slot<WH_VM_MAX_LEASES&&r->leases[slot].id)slot++;
    if(slot==WH_VM_MAX_LEASES||r->serial==UINT64_MAX)return WH_VM_LIMIT;
    WhVmAllocation *a=&r->allocations[owner];
    WhVmLease l={++r->serial,a->generation,base,bytes,owner};
    r->leases[slot]=l;a->holds++;*out=l;return WH_VM_OK;
}
static inline WhVmResult wh_vm_release(WhVmRegistry *r,uint64_t id){
    if(!r||!id)return WH_VM_INVALID;
    for(unsigned i=0;i<WH_VM_MAX_LEASES;i++){
        WhVmLease *l=&r->leases[i];
        if(l->id!=id)continue;
        if(l->owner>=WH_VM_MAX_ALLOCS)return WH_VM_INVALID;
        WhVmAllocation *a=&r->allocations[l->owner];
        if(a->generation!=l->generation||!a->holds)return WH_VM_INVALID;
        a->holds--;*l=(WhVmLease){0};return WH_VM_OK;
    }
    return WH_VM_UNKNOWN;
}
/* Full allocation retirement only. Reserve/commit changes and partial
 * invalidation must be separately mediated by the provider before admission.
 * Caller marks retirement before OS free, then completes with its result.
 * An active lease makes retirement busy: no underlying free may occur. */
static inline WhVmResult wh_vm_begin_retire(WhVmRegistry *r,uint64_t base,uint64_t generation){
    if(!r||!base||!generation)return WH_VM_INVALID;
    for(unsigned i=0;i<WH_VM_MAX_ALLOCS;i++){
        WhVmAllocation *a=&r->allocations[i];
        if(a->base!=base||a->generation!=generation)continue;
        if(a->holds||a->retiring)return WH_VM_BUSY;
        a->retiring=1;return WH_VM_OK;
    }
    return WH_VM_UNKNOWN;
}
static inline WhVmResult wh_vm_finish_retire(WhVmRegistry *r,uint64_t base,uint64_t generation,int freed){
    if(!r||!base||!generation)return WH_VM_INVALID;
    for(unsigned i=0;i<WH_VM_MAX_ALLOCS;i++){
        WhVmAllocation *a=&r->allocations[i];
        if(a->base!=base||a->generation!=generation)continue;
        if(!a->retiring||a->holds)return WH_VM_INVALID;
        if(freed)*a=(WhVmAllocation){0};else a->retiring=0;
        return WH_VM_OK;
    }
    return WH_VM_UNKNOWN;
}
#endif
