/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_GRAPHICS_PAIR_POOL_H
#define WH_GRAPHICS_PAIR_POOL_H
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#define WH_RAW_PAIR_BUCKETS 256u
#define WH_RAW_PAIR_MAX_NODES 4096u
typedef struct WhRawPair {
    struct WhRawPair *next;
    uint64_t hash;
    size_t vs,ps;
    uint32_t refs;
    uint8_t bytes[];
} WhRawPair;
typedef struct {
    WhRawPair *buckets[WH_RAW_PAIR_BUCKETS];
    size_t bytes;
    unsigned nodes;
} WhRawPairPool;
/* Caller serializes access. No cached shader semantics, native IDs, root
 * identities or driver objects. Only exact immutable source byte storage. */
static inline uint64_t wh_raw_pair_hash(const uint8_t *vs,size_t nv,const uint8_t *ps,size_t np){
    uint64_t h=UINT64_C(14695981039346656037);
    for(size_t i=0;i<nv;i++)h=(h^vs[i])*UINT64_C(1099511628211);
    h=(h^(uint64_t)nv)*UINT64_C(1099511628211);
    for(size_t i=0;i<np;i++)h=(h^ps[i])*UINT64_C(1099511628211);
    return (h^(uint64_t)np)*UINT64_C(1099511628211);
}
static inline WhRawPair *wh_raw_pair_retain(WhRawPairPool *pool,
    const uint8_t *vs,size_t nv,const uint8_t *ps,size_t np,size_t budget){
    if(!pool||!vs||!ps||!nv||!np||nv>1048576||np>1048576||pool->bytes>budget)return NULL;
    uint64_t hash=wh_raw_pair_hash(vs,nv,ps,np);
    size_t bucket=(size_t)(hash%WH_RAW_PAIR_BUCKETS);
    for(WhRawPair *p=pool->buckets[bucket];p;p=p->next){
        if(p->hash!=hash||p->vs!=nv||p->ps!=np||
            memcmp(p->bytes,vs,nv)||memcmp(p->bytes+nv,ps,np))continue;
        if(!p->refs||p->refs==UINT32_MAX)return NULL;
        p->refs++;return p;
    }
    size_t charge=sizeof(WhRawPair)+nv+np;
    if(pool->nodes>=WH_RAW_PAIR_MAX_NODES||charge>budget-pool->bytes)return NULL;
    WhRawPair *p=malloc(charge);if(!p)return NULL;
    p->hash=hash;p->vs=nv;p->ps=np;p->refs=1;
    memcpy(p->bytes,vs,nv);memcpy(p->bytes+nv,ps,np);
    p->next=pool->buckets[bucket];pool->buckets[bucket]=p;
    pool->nodes++;pool->bytes+=charge;return p;
}
/* Only a live owner held by the caller may be released. Verify pool
 * membership before dropping its reference or retiring the allocation. */
static inline int wh_raw_pair_release(WhRawPairPool *pool,WhRawPair *owner){
    if(!pool||!owner)return 0;
    for(unsigned b=0;b<WH_RAW_PAIR_BUCKETS;b++){
        WhRawPair **at=&pool->buckets[b];
        for(;*at;at=&(*at)->next){
            if(*at!=owner)continue;
            WhRawPair *p=*at;
            size_t charge=sizeof(*p)+p->vs+p->ps;
            if(!p->refs||!pool->nodes||pool->bytes<charge)return 0;
            if(--p->refs)return 1;
            *at=p->next;pool->bytes-=charge;pool->nodes--;free(p);
            return 1;
        }
    }
    return 0;
}
#endif
