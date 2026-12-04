/* SPDX-License-Identifier: GPL-3.0-only */
#include "../../guest/native-input-wire.h"
#include <assert.h>
#include <stdio.h>
#include <stdlib.h>

int main(int argc,char **argv){
    WhInputLayout l={0};
    WhInputElement a={.index=3,.slot=1,.offset=0,.format=16,.rate=1,.step=1,.name="instanceOffset"};
    WhInputElement b={.slot=0,.offset=0,.format=16,.name="position"};
    WhInputElement c={.index=7,.slot=0,.offset=UINT32_MAX,.format=28,.name="color"};
    assert(wh_ia_add_element(&l,&a)&&wh_ia_add_element(&l,&b)&&wh_ia_add_element(&l,&c));
    assert(!wh_ia_add_element(&l,&b)&&l.count==3);
    WhInputElement bad=a;bad.step=2;assert(!wh_ia_add_element(&l,&bad));
    bad=b;memcpy(bad.name,"POSITION",9);assert(!wh_ia_add_element(&l,&bad));
    bad=c;bad.rate=1;bad.step=1;assert(!wh_ia_add_element(&l,&bad));
    uint32_t strides[32]={12,8};
    uint8_t bytes[WH_INPUT_SPEC_MAX];memset(bytes,0xa5,sizeof(bytes));
    assert(!wh_ia_spec(&l,4,strides,1,bytes,sizeof(bytes))&&bytes[0]==0xa5);
    assert(!wh_ia_spec(&l,4,strides,3,bytes,287)&&bytes[0]==0xa5);
    size_t n=wh_ia_spec(&l,4,strides,3,bytes,sizeof(bytes));assert(n==288);
    if(argc==2){
        FILE *f=fopen(argv[1],"wb");if(!f)return 1;
        if(fwrite(bytes,1,n,f)!=n||fclose(f))return 1;
    }else if(argc!=1)return 1;
    WhInputDraw d={.image=1,.pipeline=2,.count=6,.instances=2,.first=2,
        .index={.format=57,.resource=5,.bytes=16},.view_count=2,
        .views={{.slot=0,.resource=3,.offset=12,.bytes=48},{.slot=1,.resource=4,.offset=8,.bytes=16}}};
    uint8_t draw[WH_INPUT_DRAW_MAX];assert(wh_ia_draw(&d,draw,sizeof(draw))==136);
    d.first=3;assert(!wh_ia_draw(&d,draw,sizeof(draw)));d.first=2;
    d.views[1].slot=0;assert(!wh_ia_draw(&d,draw,sizeof(draw)));d.views[1].slot=1;
    d.views[1].offset=UINT64_MAX;assert(!wh_ia_draw(&d,draw,sizeof(draw)));d.views[1].offset=8;
    assert(!wh_ia_draw(&d,draw,135));
    puts("P1 GUEST_INPUT_WIRE PASS layout_bytes=288 draw_bytes=136 negatives=10");
    return 0;
}
