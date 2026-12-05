/* SPDX-License-Identifier: GPL-3.0-only */
#include "va-index.h"
#include <assert.h>
#include <stdio.h>
#define COUNT 4096u
static uint32_t random_state=0x9e3779b9u;
static uint32_t next_random(void){random_state=random_state*1664525u+1013904223u;return random_state;}
int main(void){
    WhVaIndex index={0};
    static unsigned owners[COUNT];
    static uint64_t base[COUNT],size[COUNT];
    static unsigned char live[COUNT];
    uint64_t cursor=UINT64_C(0x100000000);
    assert(!wh_va_find(&index,cursor,4));
    assert(!wh_va_append(&index,cursor,4,owners));
    for(unsigned i=0;i<COUNT;i++){
        base[i]=cursor;size[i]=4u*(1u+(next_random()>>16)%1024u);
        assert(wh_va_reserve(&index));
        assert(wh_va_append(&index,base[i],size[i],&owners[i]));
        live[i]=1;cursor+=65536;
    }
    assert(index.count==COUNT&&index.capacity==COUNT);
    assert(!wh_va_remove(&index,base[0],&owners[1]));
    assert(wh_va_reserve(&index));
    assert(!wh_va_append(&index,base[COUNT-1]+1,4,owners));
    assert(!wh_va_append(&index,UINT64_MAX-2,4,owners));
    assert(!wh_va_append(&index,cursor,0,owners));
    assert(!wh_va_append(&index,cursor,4,NULL));
    for(unsigned pass=0;pass<65536;pass++){
        unsigned i=(next_random()>>12)%COUNT;
        if(pass%13==0&&live[i]){
            assert(wh_va_remove(&index,base[i],&owners[i]));live[i]=0;
            assert(!wh_va_remove(&index,base[i],&owners[i]));
        }
        uint64_t offset=(next_random()>>12)%(size[i]+16);
        uint64_t bytes=(next_random()>>16)%512;
        uint64_t address=base[i]+offset;
        void *expected=NULL;
        for(unsigned j=0;j<COUNT;j++){
            if(live[j]&&bytes&&address>=base[j]&&address-base[j]<=size[j]&&bytes<=size[j]-(address-base[j])){
                expected=&owners[j];break;
            }
        }
        assert(wh_va_find(&index,address,bytes)==expected);
    }
    for(unsigned i=0;i<COUNT;i++){
        if(live[i])assert(wh_va_remove(&index,base[i],&owners[i]));
        assert(!wh_va_find(&index,base[i],1));
    }
    assert(index.count==0);
    assert(wh_va_append(&index,cursor,256,owners));
    assert(wh_va_find(&index,cursor+255,1)==owners);
    assert(!wh_va_find(&index,cursor+256,1));
    assert(!wh_va_find(&index,cursor,UINT64_MAX));
    assert(wh_va_overlaps(&index,cursor-1,2));
    assert(!wh_va_overlaps(&index,cursor-1,1));
    assert(wh_va_overlaps(&index,cursor+255,2));
    assert(!wh_va_overlaps(&index,cursor+256,1));
    assert(wh_va_overlaps(&index,UINT64_MAX-2,4));
    assert(wh_va_overlaps(&index,cursor,0));
    assert(!wh_va_find(&index,base[0],1));
    wh_va_clear(&index);assert(!index.entries&&!index.count&&!index.capacity);
    puts("VA INDEX PASS entries=4096 differential=65536 stale=checked overflow=checked");
    return 0;
}
