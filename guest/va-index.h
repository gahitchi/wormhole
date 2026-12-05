/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_VA_INDEX_H
#define WH_VA_INDEX_H
#include <stdint.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>

/* Borrowed owners; the caller must serialize mutation, lookup and owner
 * retention. This does not add thread safety to the surrounding provider.
 * Addresses are monotonically assigned by the device; never recycle them.
 * Keep only live ranges, not historical addresses or alignment padding. */
typedef struct { uint64_t base, size; void *owner; } WhVaEntry;
typedef struct { WhVaEntry *entries; size_t count, capacity; } WhVaIndex;

static inline int wh_va_reserve(WhVaIndex *index){
    if(index->count<index->capacity)return 1;
    const size_t max=SIZE_MAX/sizeof(WhVaEntry);
    if(index->count>=max)return 0;
    size_t capacity=index->capacity?index->capacity:16;
    if(index->capacity){
        capacity=index->capacity>max/2?max:index->capacity*2;
    }
    if(capacity>max)return 0;
    WhVaEntry *entries=realloc(index->entries,capacity*sizeof(*entries));
    if(!entries)return 0;
    index->entries=entries;index->capacity=capacity;return 1;
}
/* Requires reserved capacity, so publication after a native create cannot
 * fail from allocation pressure. Check monotonic non-overlap independently. */
static inline int wh_va_append(WhVaIndex *index,uint64_t base,uint64_t size,void *owner){
    if(!base||!size||size>UINT64_MAX-base||!owner||index->count>=index->capacity)return 0;
    if(index->count){
        WhVaEntry last=index->entries[index->count-1];
        if(base<last.base+last.size)return 0;
    }
    index->entries[index->count++]=(WhVaEntry){base,size,owner};return 1;
}
static inline size_t wh_va_upper(const WhVaIndex *index,uint64_t address){
    size_t lo=0,hi=index->count;
    while(lo<hi){
        size_t mid=lo+(hi-lo)/2;
        if(index->entries[mid].base<=address)lo=mid+1;else hi=mid;
    }
    return lo;
}
static inline void *wh_va_find(const WhVaIndex *index,uint64_t address,uint64_t bytes){
    if(!bytes)return NULL;
    size_t upper=wh_va_upper(index,address);
    if(!upper)return NULL;
    const WhVaEntry *entry=&index->entries[upper-1];
    uint64_t offset=address-entry->base;
    return offset<=entry->size&&bytes<=entry->size-offset?entry->owner:NULL;
}
/* Check the entire half-open interval, including ranges that start
 * inside it. Invalid or wrapping intervals are never treated as free. */
static inline int wh_va_overlaps(const WhVaIndex *index,uint64_t address,uint64_t bytes){
    if(!bytes||bytes>UINT64_MAX-address)return 1;
    size_t upper=wh_va_upper(index,address);
    if(upper){
        const WhVaEntry *e=&index->entries[upper-1];
        if(address-e->base<e->size)return 1;
    }
    return upper<index->count&&index->entries[upper].base-address<bytes;
}
static inline int wh_va_remove(WhVaIndex *index,uint64_t base,void *owner){
    size_t upper=wh_va_upper(index,base);
    if(!upper)return 0;
    size_t at=upper-1;
    if(index->entries[at].base!=base||index->entries[at].owner!=owner)return 0;
    memmove(index->entries+at,index->entries+upper,(index->count-upper)*sizeof(*index->entries));
    index->entries[--index->count]=(WhVaEntry){0};
    return 1;
}
static inline void wh_va_clear(WhVaIndex *index){
    free(index->entries);*index=(WhVaIndex){0};
}
#endif
