/* SPDX-License-Identifier: GPL-3.0-only */
#include "../../../guest/timestamp-writeback.h"
#include <assert.h>
#include <stdio.h>
static void add(WhTimestampProjection *p,uint64_t phys,uint64_t n,uint64_t id,uint64_t off){
    assert(wh_timestamp_projection_add(p,(WhTimestampRange){phys,n,id,off}));
}
static int oracle(const WhTimestampRange *r,size_t n){
    for(size_t i=0;i<n;i++)for(size_t j=0;j<i;j++){
        uint64_t lo=r[i].physical>r[j].physical?r[i].physical:r[j].physical;
        if(lo<r[i].physical+r[i].bytes&&lo<r[j].physical+r[j].bytes){
            if(r[i].resource!=r[j].resource||
               r[i].offset+(lo-r[i].physical)!=r[j].offset+(lo-r[j].physical))return 0;
        }
    }
    return 1;
}
static uint32_t random_state=0x2036a1u;
static uint32_t next(void){random_state=random_state*1664525u+1013904223u;return random_state;}
int main(void){
    WhTimestampProjection p={0};
    assert(wh_timestamp_projection_validate(&p));
    add(&p,0x1000,64,1,0);add(&p,0x1010,16,1,16);add(&p,0x1030,64,1,48);
    add(&p,0x1070,8,2,0);
    assert(wh_timestamp_projection_validate(&p));wh_timestamp_projection_clear(&p);
    add(&p,0x1000,64,1,0);add(&p,0x1020,8,1,0);
    assert(!wh_timestamp_projection_validate(&p));wh_timestamp_projection_clear(&p);
    add(&p,0x1000,64,1,0);add(&p,0x1010,16,2,16);
    assert(!wh_timestamp_projection_validate(&p));wh_timestamp_projection_clear(&p);
    assert(!wh_timestamp_projection_add(&p,(WhTimestampRange){UINT64_MAX-7,8,1,0}));
    assert(!wh_timestamp_projection_add(&p,(WhTimestampRange){8,8,1,UINT64_MAX-7}));
    assert(!wh_timestamp_projection_add(&p,(WhTimestampRange){9,8,1,0}));
    assert(!wh_timestamp_projection_add(&p,(WhTimestampRange){8,8,0,0}));
    for(unsigned i=0;i<65536;i++)add(&p,0x1000+(uint64_t)i*8,8,1,(uint64_t)i*8);
    assert(!wh_timestamp_projection_add(&p,(WhTimestampRange){8,8,1,0}));
    assert(wh_timestamp_projection_validate(&p));wh_timestamp_projection_clear(&p);
    /* Differential check against the simple pairwise oracle. Mix matching
     * affine maps, conflicting aliases, duplicate and nested intervals. */
    for(unsigned pass=0;pass<20000;pass++){
        size_t n=1+next()%24;
        for(size_t i=0;i<n;i++){
            uint64_t off=(next()>>8)%32*8;
            uint64_t len=(1+(next()>>8)%8)*8;
            uint64_t id=1+(next()>>8)%3;
            uint64_t physical=0x1000+off;
            if(pass%3==0)id=1;
            if(pass%7==0)physical+=id*0x1000;
            if(pass%5==0)off=(next()>>8)%32*8;
            add(&p,physical,len,id,off);
        }
        int expected=oracle(p.ranges,p.count);
        assert(wh_timestamp_projection_validate(&p)==expected);
        wh_timestamp_projection_clear(&p);
    }
    /* Mixed-width writes may share an affine mirror, never two owners. */
    assert(wh_timestamp_projection_add_aligned(&p,(WhTimestampRange){0x1004,4,1,4},4));
    assert(!wh_timestamp_projection_add(&p,(WhTimestampRange){0x1004,4,1,4}));
    assert(wh_timestamp_projection_add(&p,(WhTimestampRange){0x1000,8,1,0}));
    assert(wh_timestamp_projection_validate(&p));
    assert(wh_timestamp_projection_add_aligned(&p,(WhTimestampRange){0x1004,4,2,4},4));
    assert(!wh_timestamp_projection_validate(&p));wh_timestamp_projection_clear(&p);
    assert(!wh_timestamp_projection_add_aligned(&p,(WhTimestampRange){0x1004,4,1,4},0));
    assert(!wh_timestamp_projection_add_aligned(&p,(WhTimestampRange){0x1002,4,1,4},4));
    puts("V07 TIMESTAMP_PROJECTION PASS oracle=20000 cap=65536");
    puts("V07 DWORD_PROJECTION PASS mixed_width=1 conflict=1 invalid=3");
}
