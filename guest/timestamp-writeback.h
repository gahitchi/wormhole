/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_TIMESTAMP_WRITEBACK_H
#define WH_TIMESTAMP_WRITEBACK_H
#include <stdint.h>
#include <stddef.h>
#include <stdlib.h>

/* Bound by the host ordered timestamp resolve budget. Each projection run
 * covers at least one aligned eight-byte result (page size is 64 KiB). */
#define WH_TIMESTAMP_PROJECTION_MAX 65536u
typedef struct {
    uint64_t physical,bytes,resource,offset;
} WhTimestampRange;
typedef struct {
    WhTimestampRange *ranges;
    size_t count,capacity;
} WhTimestampProjection;
static inline void wh_timestamp_projection_clear(WhTimestampProjection *p){
    free(p->ranges);*p=(WhTimestampProjection){0};
}
static inline int wh_timestamp_projection_add_aligned(WhTimestampProjection *p,WhTimestampRange r,unsigned alignment){
    if((alignment!=4&&alignment!=8)||!r.resource||!r.physical||!r.bytes||
       (r.physical|r.bytes|r.offset)%alignment||
       r.bytes>UINT64_MAX-r.physical||r.bytes>UINT64_MAX-r.offset||
       p->count>=WH_TIMESTAMP_PROJECTION_MAX)return 0;
    if(p->count==p->capacity){
        size_t next=p->capacity?p->capacity*2:32;
        if(next>WH_TIMESTAMP_PROJECTION_MAX)next=WH_TIMESTAMP_PROJECTION_MAX;
        WhTimestampRange *ranges=realloc(p->ranges,next*sizeof(*ranges));
        if(!ranges)return 0;
        p->ranges=ranges;p->capacity=next;
    }
    p->ranges[p->count++]=r;return 1;
}
static inline int wh_timestamp_projection_add(WhTimestampProjection *p,WhTimestampRange r){return wh_timestamp_projection_add_aligned(p,r,8);}
static inline int wh_timestamp_range_compare(const void *a,const void *b){
    const WhTimestampRange *x=a,*y=b;
    return (x->physical>y->physical)-(x->physical<y->physical);
}
/* All overlapping ranges must name the same bytes of the same mirror.
 * A sweep against the furthest-reaching active range suffices: every
 * admitted overlap shares the same resource and affine address mapping.
 * Disjoint and adjacent ranges can belong to distinct resources. */
static inline int wh_timestamp_projection_validate(WhTimestampProjection *p){
    if(!p->count)return 1;
    qsort(p->ranges,p->count,sizeof(*p->ranges),wh_timestamp_range_compare);
    WhTimestampRange active=p->ranges[0];
    uint64_t end=active.physical+active.bytes;
    for(size_t i=1;i<p->count;i++){
        WhTimestampRange r=p->ranges[i];
        uint64_t next_end=r.physical+r.bytes;
        if(r.physical<end){
            uint64_t delta=r.physical-active.physical;
            if(r.resource!=active.resource||r.offset!=active.offset+delta)return 0;
            if(next_end<=end)continue;
        }
        active=r;end=next_end;
    }
    return 1;
}
#endif
