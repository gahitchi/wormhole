/* SPDX-License-Identifier: GPL-3.0-only */
#include "../../guest/native-resource-policy.h"
#include <assert.h>
#include <stdio.h>
int main(void){
    static const struct { unsigned fmt, general, clear; } registry[]={
#define WH_FORMAT(dxgi,vk,bytes,gfx,channels,execution,xg,general,clear,storage) {dxgi,general,clear},
#include "../../guest/retail-formats.def"
#undef WH_FORMAT
    };
    unsigned total=0,accepted=0,opaque=0,negative=0;
    for(unsigned f=0;f<sizeof(registry)/sizeof(registry[0]);f++){
        unsigned dxgi=registry[f].fmt;
        const unsigned high[]={0,0x00300000,0x00c00000,0x00800000,0x00f00000,0x40000000};
        for(unsigned h=0;h<sizeof(high)/sizeof(high[0]);h++)for(unsigned low=0;low<16;low++){
            const unsigned flags=high[h]|low;
            struct wh_native_resource_plan p=wh_native_resource_plan(3,2560,1440,1,1,dxgi,1,0,0,0,flags);
            const int expected=registry[f].general&&!(low&2)&&low!=8&&
                (h<2||(h==2&&(low==1||low==5)))&&
                (dxgi!=67||low==0)&&(!(low&4)||dxgi!=29)&&
                (!(low&1)||registry[f].clear||wh_integer_class(dxgi)!=WH_CLEAR_NONE);
            assert((p.profile!=0)==expected);
            if(expected){
                assert(p.usage==low&&p.texel_bytes&&p.channels);
                assert(p.profile==h+1);
                accepted++;
                if(h==2)opaque++;
            }else{
                assert(!p.usage&&!p.texel_bytes&&!p.channels);
                negative++;
            }
            total++;
        }
    }
    assert(opaque==75&&total==44*6*16&&accepted+negative==total);
    assert(wh_native_resource_plan(3,2560,1440,1,1,17,1,0,0,0,0xc00005).usage==5);
    assert(!wh_native_resource_plan(3,2560,1440,1,1,17,1,0,258,0,0xc00005).profile);
    assert(!wh_native_resource_plan(3,2560,1440,1,2,17,1,0,0,0,0xc00005).profile);
    assert(!wh_native_resource_plan(3,2560,1440,1,1,17,4,0,0,0,0xc00005).profile);
    assert(!wh_native_resource_plan(3,2560,1440,1,1,17,1,0,0,4096,0xc00005).profile);
    assert(!wh_native_resource_plan(3,2560,1440,1,1,999,1,0,0,0,0xc00005).profile);
    printf("P0 RESOURCE_POLICY PASS total=%u accepted=%u rejected=%u opaque=%u geometry_negatives=5\n",total,accepted,negative,opaque);
    return 0;
}
