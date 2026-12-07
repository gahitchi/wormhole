/* SPDX-License-Identifier: GPL-3.0-only */
#include "../../guest/native-copy-footprint.h"
#include "../../guest/native-sampler-filter.h"
#include <assert.h>
#include <stdio.h>
int main(void){
    struct wh_footprint_desc d={.dimension=3,.width=10,.height=6,.depth_array=2,
        .mips=2,.format=28,.samples=1};
    struct wh_footprint_plan p;
    assert(wh_fp_plan(&d,&p)&&p.count==4);
    uint64_t total=0,cursor=0;
    struct wh_footprint f;
    assert(wh_fp_total(&p,0,2,512,&total)&&total==2068);
    assert(wh_fp_next(&p,0,512,&cursor,&f)&&f.offset==512&&f.row_bytes==40&&f.pitch==256&&f.rows==6&&cursor==1320);
    assert(wh_fp_next(&p,1,512,&cursor,&f)&&f.offset==2048&&f.width==5&&f.height==3&&f.row_bytes==20&&cursor==2068);
    assert(wh_fp_total(&p,2,2,0,&total)&&total==2068);
    assert(!wh_fp_total(&p,3,2,0,&total));
    assert(!wh_fp_total(&p,0,1,UINT64_MAX-8,&total));
    d.format=98;d.width=7;d.height=5;d.mips=3;d.depth_array=1;
    assert(wh_fp_plan(&d,&p));cursor=0;
    assert(wh_fp_next(&p,0,0,&cursor,&f)&&f.width==8&&f.height==8&&f.rows==2&&f.row_bytes==32&&cursor==288);
    assert(wh_fp_next(&p,1,0,&cursor,&f)&&f.offset==512&&f.width==4&&f.height==4&&f.rows==1&&f.row_bytes==16&&cursor==528);
    assert(wh_fp_next(&p,2,0,&cursor,&f)&&f.offset==1024&&cursor==1040);
    d.format=28;d.dimension=4;d.width=5;d.height=3;d.depth_array=4;d.mips=0;
    assert(wh_fp_plan(&d,&p)&&p.mips==3&&p.count==3);
    cursor=0;assert(wh_fp_next(&p,0,0,&cursor,&f)&&f.depth==4&&cursor==2836);
    assert(wh_fp_next(&p,1,0,&cursor,&f)&&f.depth==2&&f.height==1&&f.row_bytes==8&&cursor==3336);
    d.format=45;assert(!wh_fp_plan(&d,&p));
    d.format=28;d.samples=4;assert(!wh_fp_plan(&d,&p));d.samples=1;
    d.dimension=1;d.width=513;d.height=1;d.depth_array=1;d.mips=1;d.format=0;d.layout=1;
    assert(wh_fp_plan(&d,&p));cursor=0;
    assert(wh_fp_next(&p,0,0,&cursor,&f)&&f.row_bytes==513&&f.pitch==768&&cursor==513);
    d.width=UINT32_MAX;assert(wh_fp_plan(&d,&p));assert(!wh_fp_total(&p,0,1,0,&total));
    unsigned cases=0;
    for(unsigned reduction=0;reduction<4;reduction++)for(unsigned low=0;low<128;low++){
        struct wh_sampler_filter f2;
        const int valid=low==0x55||!(low&~0x15u);
        assert(wh_sampler_filter(low|(reduction<<7),4,8,&f2)==valid);
        if(valid){
            assert(f2.comparison==(reduction==1?4:0));
            assert(f2.reduction==(reduction>=2?reduction-1:0));
            assert(f2.aniso==(low==0x55?8:1));cases++;
        }
    }
    struct wh_sampler_filter sf;
    assert(!wh_sampler_filter(0x55,0,3,&sf));
    assert(!wh_sampler_filter(0x80,1,1,&sf));
    assert(!wh_sampler_filter(0x200,0,1,&sf));
    printf("V07 COPY_FOOTPRINT_SAMPLER PASS filters=%u mip=1 array=1 bc=1 volume=1 buffer=1 overflow=1\n",cases);
}
