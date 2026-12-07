/* SPDX-License-Identifier: GPL-3.0-only */
#include "../../guest/sparse-texture-layout.h"
#include <assert.h>
#include <stdio.h>
int main(void){
    WhSparseTextureLayout l;WhSparseTextureTile t;uint32_t index;
    uint64_t g[13]={512,256,2,10,2,128,128,65536,24*65536,10*65536,2*65536,12*65536,0};
    assert(wh_st_layout(&l,28,g));
    assert(l.total==24&&l.per_layer==12&&l.standard_tiles==10&&l.tail_tiles==2);
    assert(l.nx[0]==4&&l.ny[0]==2&&l.start[1]==8);
    assert(wh_st_index(&l,0,3,1,0,&index)&&index==7);
    assert(wh_st_index(&l,11,1,0,0,&index)&&index==21);
    assert(wh_st_index(&l,19,1,0,0,&index)&&index==23);
    assert(wh_st_tile(&l,23,&t)&&t.tail&&t.layer==1&&t.x==1&&t.span==2);
    for(uint32_t i=0;i<l.total;i++){
        assert(wh_st_tile(&l,i,&t));
        assert(wh_st_index(&l,t.layer*l.mips+t.mip,t.x,t.y,0,&index)&&index==i);
    }
    assert(!wh_st_index(&l,0,4,0,0,&index));
    assert(!wh_st_index(&l,0,0,0,1,&index));
    assert(!wh_st_index(&l,19,0,1,0,&index));
    assert(!wh_st_index(&l,20,0,0,0,&index));
    assert(!wh_st_tile(&l,24,&t));
    g[12]=1;assert(!wh_st_layout(&l,28,g));g[12]=0;
    g[7]=4096;assert(!wh_st_layout(&l,28,g));g[7]=65536;
    g[5]=64;assert(!wh_st_layout(&l,28,g));g[5]=128;
    g[10]=0;assert(!wh_st_layout(&l,28,g));g[10]=2*65536;
    g[4]=1;assert(!wh_st_layout(&l,28,g));g[4]=2;
    g[11]=65536;assert(!wh_st_layout(&l,28,g));g[11]=12*65536;
    assert(!wh_st_layout(&l,0,g));
    uint64_t bc[13]={513,257,1,1,1,512,256,65536,4*65536,0,0,0,0};
    assert(wh_st_layout(&l,71,bc)&&l.total==4&&l.nx[0]==2&&l.ny[0]==2);
    uint64_t packed[13]={32,32,1,6,0,128,128,65536,65536,0,65536,0,1};
    assert(wh_st_layout(&l,28,packed)&&l.total==1&&l.standard_tiles==0);
    puts("V07 GUEST_RESERVED_TEXTURE_LAYOUT PASS array=1 packed=1 bc=1 all_packed=1 roundtrip=24 negatives=12");
    return 0;
}
