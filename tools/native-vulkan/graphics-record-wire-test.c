/* SPDX-License-Identifier: GPL-3.0-only */
#include "../../guest/graphics-record-wire.h"
#include <assert.h>
#include <stdio.h>
int main(void){
    const uint8_t root[]={'r'},vs[]={'v'},ps[]={'s'};
    WhGraphicsRecord records[2]={{2,7,{11,1,2,3,4,5,6,7}},{2,8,{19,1,2,3,4,5,6,7}}};
    WhGraphicsGuestBuffer buffer={0x1000,9,16,128};
    uint8_t out[159],expected[159]={0};
    memcpy(expected,"WHGRS1\0\0",8);
    expected[8]=2;expected[12]=15;expected[16]=2;expected[20]=1;
    expected[32]=expected[36]=expected[40]=1;memcpy(expected+44,"rvs",3);
    for(unsigned i=0;i<2;i++){
        size_t at=47+40*i;expected[at]=2;expected[at+4]=(uint8_t)(7+i);
        expected[at+8]=(uint8_t)(11+8*i);
        for(unsigned j=1;j<8;j++)expected[at+8+4*j]=(uint8_t)j;
    }
    expected[128]=16;expected[135]=9;expected[143]=16;expected[151]=128;
    assert(wh_graphics_record_wire(2,root,1,vs,1,ps,1,records,2,&buffer,1,out,sizeof(out))==sizeof(out));
    assert(!memcmp(out,expected,sizeof(out)));
    assert(!wh_graphics_record_wire(2,root,1,vs,1,ps,1,records,2,&buffer,1,out,sizeof(out)-1));
    records[1].descriptor=7;
    assert(!wh_graphics_record_wire(2,root,1,vs,1,ps,1,records,2,&buffer,1,out,sizeof(out)));
    records[1].descriptor=8;buffer.bytes=0;
    assert(!wh_graphics_record_wire(2,root,1,vs,1,ps,1,records,2,&buffer,1,out,sizeof(out)));
    assert(!memcmp(out,expected,sizeof(out)));
    puts("V07 GUEST_GRAPHICS_RECORD_WIRE PASS bytes=159 negatives=3");
    return 0;
}
