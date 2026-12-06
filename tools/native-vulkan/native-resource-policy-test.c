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
                (dxgi!=67||low==0)&&(!(low&4)||(dxgi!=29&&dxgi!=91))&&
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
    assert(opaque==82&&total==44*6*16&&accepted+negative==total);
    assert(wh_native_resource_plan(3,2560,1440,1,1,17,1,0,0,0,0xc00005).usage==5);
    for(unsigned fmt=24;fmt<=26;fmt+=2){
        struct wh_native_resource_plan p=wh_native_resource_plan(3,2560,1440,1,1,fmt,1,0,0,0,0xc00005);
        assert(p.profile==WH_RESOURCE_OPAQUE_ATTACHMENT&&p.usage==5&&p.texel_bytes==4&&p.clear_class==WH_CLEAR_FLOAT);
        assert(!wh_native_resource_plan(3,2560,1440,1,1,fmt,1,0,258,0,0xc00005).profile);
        assert(!wh_native_resource_plan(3,2560,1440,1,1,fmt,1,0,0,0,0x04c00005).profile);
    }
    for(unsigned modifier=0;modifier<3;modifier++){
        const unsigned high[]={0,0x00300000,0x00c00000};
        for(unsigned low=1;low<=5;low+=4){
            struct wh_native_resource_plan p=wh_native_resource_plan(3,994,624,1,1,87,1,0,0,0,high[modifier]|low);
            assert(p.profile==modifier+1&&p.usage==low&&p.texel_bytes==4&&p.clear_class==WH_CLEAR_FLOAT);
            struct wh_native_resource_plan srgb=wh_native_resource_plan(3,994,624,1,1,91,1,0,0,0,high[modifier]|low);
            assert((srgb.profile!=0)==(low==1));
        }
    }
    assert(!wh_native_resource_plan(3,994,624,1,1,87,1,0,258,0,0xc00005).profile);
    assert(!wh_native_resource_plan(3,994,624,1,1,87,1,0,0,0,0x40c00005).profile);
    assert(!wh_native_resource_plan(3,2560,1440,1,1,17,1,0,258,0,0xc00005).profile);
    assert(!wh_native_resource_plan(3,2560,1440,1,2,17,1,0,0,0,0xc00005).profile);
    assert(!wh_native_resource_plan(3,2560,1440,1,1,17,4,0,0,0,0xc00005).profile);
    assert(!wh_native_resource_plan(3,2560,1440,1,1,17,1,0,0,4096,0xc00005).profile);
    assert(!wh_native_resource_plan(3,2560,1440,1,1,999,1,0,0,0,0xc00005).profile);
    uint64_t end=0,maximum=0,offset=0,total_bytes=0;
    assert(wh_resource_append(&end,&maximum,45056,4096,&offset)&&offset==0);
    assert(wh_resource_append(&end,&maximum,65536,65536,&offset)&&offset==65536);
    assert(wh_resource_append(&end,&maximum,41984,256,&offset)&&offset==131072);
    assert(wh_resource_finish(end,maximum,&total_bytes)&&total_bytes==196608);
    const uint64_t saved_end=end,saved_max=maximum,saved_offset=offset;
    for(unsigned i=0;i<5;i++){
        const uint64_t sizes[]={0,UINT64_MAX,65536,65536,UINT64_MAX-1};
        const uint64_t aligns[]={256,256,0,3,65536};
        assert(!wh_resource_append(&end,&maximum,sizes[i],aligns[i],&offset));
        assert(end==saved_end&&maximum==saved_max&&offset==saved_offset);
    }
    assert(!wh_resource_finish(UINT64_MAX,65536,&total_bytes)&&total_bytes==196608);
    printf("P0 RESOURCE_POLICY PASS total=%u accepted=%u rejected=%u opaque=%u geometry_negatives=5 aggregate_negatives=6\n",total,accepted,negative,opaque);
    return 0;
}
