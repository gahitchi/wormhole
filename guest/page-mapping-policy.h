/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_PAGE_MAPPING_POLICY_H
#define WH_PAGE_MAPPING_POLICY_H
#include <stdint.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>

/* Queue mapping ABI, independently marshaled from the reviewed slot
 * contract. All guest arrays are snapshotted before GPU synchronization.
 * XMem remains the authority for page tokens, reservation ownership,
 * aliases, overlapping batch order, and invalidation callbacks. */
#define WH_MAP_PAGE UINT64_C(65536)
#define WH_MAP_MAX_BATCHES 65536u
#define WH_MAP_MAX_RANGES 1048576u
#define WH_MAP_MAX_PAGES 262144u
typedef struct { uint32_t mode,source,count; } WhPageRange;
typedef struct { uint64_t destination; uint32_t count,padding; const WhPageRange *ranges; } WhPageBatch;
_Static_assert(sizeof(WhPageRange)==12,"page range ABI");
_Static_assert(sizeof(WhPageBatch)==24&&offsetof(WhPageBatch,ranges)==16,"page batch ABI");
typedef struct { WhPageBatch *batches; uint32_t count,range_count; uint64_t changed_pages; } WhPageSnapshot;
typedef int (*WhPageRead)(void *ctx,const void *src,void *dst,size_t bytes);
enum { WH_MAP_OK=0, WH_MAP_INVALID=1, WH_MAP_LIMIT=2, WH_MAP_NOMEM=3 };
static inline void wh_page_snapshot_free(WhPageSnapshot *s){
    if(s->batches){for(uint32_t i=0;i<s->count;i++)free((void *)s->batches[i].ranges);}
    free(s->batches);*s=(WhPageSnapshot){0};
}
/* ReadProcessMemory in the PE provider, checked fixtures on the host.
 * No pointer supplied by the caller is retained. On error the output
 * remains empty; partial ranges are never passed to XMem. */
static inline int wh_page_snapshot(WhPageSnapshot *out,uint32_t count,
    const WhPageBatch *batches,uint64_t source,uint32_t pages,WhPageRead read,void *ctx){
    if(!out||out->batches||out->count||!count||!batches||!read||
       (uintptr_t)batches%_Alignof(WhPageBatch)||source%WH_MAP_PAGE||
       (uint64_t)pages*WH_MAP_PAGE>UINT64_MAX-source)return WH_MAP_INVALID;
    if(count>WH_MAP_MAX_BATCHES)return WH_MAP_LIMIT;
    uint64_t source_end=source+(uint64_t)pages*WH_MAP_PAGE;
    WhPageSnapshot temp={0};
    temp.batches=calloc(count,sizeof(*temp.batches));
    if(!temp.batches)return WH_MAP_NOMEM;
    int err=WH_MAP_INVALID;
    for(uint32_t i=0;i<count;i++){
        WhPageBatch b={0};
        size_t off=(size_t)i*sizeof(b);
        if(off>UINTPTR_MAX-(uintptr_t)batches||
           !read(ctx,(const void *)((uintptr_t)batches+off),&b,sizeof(b)))goto fail;
        if(!b.destination||b.destination%WH_MAP_PAGE||
           (!!b.count!=!!b.ranges)||
           (b.ranges&&(uintptr_t)b.ranges%_Alignof(WhPageRange)))goto fail;
        if(b.count>WH_MAP_MAX_RANGES-temp.range_count){err=WH_MAP_LIMIT;goto fail;}
        WhPageRange *ranges=NULL;
        if(b.count){
            size_t bytes=(size_t)b.count*sizeof(*ranges);
            if(bytes>UINTPTR_MAX-(uintptr_t)b.ranges)goto fail;
            ranges=malloc(bytes);
            if(!ranges){err=WH_MAP_NOMEM;goto fail;}
            if(!read(ctx,b.ranges,ranges,bytes)){free(ranges);goto fail;}
        }
        temp.batches[i]=(WhPageBatch){b.destination,b.count,0,ranges};
        temp.count=i+1;temp.range_count+=b.count;
        uint64_t cursor=b.destination;
        for(uint32_t j=0;j<b.count;j++){
            const WhPageRange r=ranges[j];
            if(r.mode==3)continue; /* no destination cursor advance */
            if(r.mode>2)goto fail;
            if(r.mode==0&&(!source||r.source>pages||r.count>pages-r.source))goto fail;
            if(r.mode==1&&(!source||r.source>=pages))goto fail;
            if(r.count>WH_MAP_MAX_PAGES-temp.changed_pages){err=WH_MAP_LIMIT;goto fail;}
            uint64_t bytes=(uint64_t)r.count*WH_MAP_PAGE;
            if(bytes>UINT64_MAX-cursor)goto fail;
            cursor+=bytes;temp.changed_pages+=r.count;
        }
        if(b.destination<source_end&&source<cursor)goto fail;
    }
    *out=temp;return WH_MAP_OK;
fail:
    wh_page_snapshot_free(&temp);
    return err;
}
#endif
