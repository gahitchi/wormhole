// SPDX-License-Identifier: GPL-3.0-only
#include "../../guest/depth-attachment-policy.h"
#include <assert.h>
#include <stdio.h>
int main(void){
    unsigned count=0;
    for(unsigned f=0;f<128;f++)for(unsigned n=0;n<=9;n++)for(unsigned low=0;low<16;low++)for(unsigned high=0;high<4;high++){
        uint32_t bits=low|(high&1?WH_DEPTH_OPAQUE_HINT:0)|(high&2?0x40000000u:0);
        int depth=f==19||f==20||f==39||f==40||f==44||f==45||f==53||f==55;
        int valid=depth&&(n==1||n==2||n==4||n==8)&&(low==2||low==10)&&!(high&2);
#if defined(WH_ENABLE_OPAQUE_DEPTH_HINT) && WH_ENABLE_OPAQUE_DEPTH_HINT == 1
        valid=valid&&(!(high&1)||n==1);
#else
        valid=valid&&!(high&1);
#endif
        assert(wh_depth_attachment_flags(f,n,bits)==(valid?low:UINT32_MAX));count++;
    }
    unsigned queries=0;
    for(unsigned f=0;f<128;f++)for(unsigned n=0;n<9;n++)for(unsigned i=0;i<16;i++)for(unsigned low=2;low<=6;low+=4){
        uint32_t bits=low|(i&1?0x00300000u:0)|(i&2?0x00800000u:0)|(i&4?0x04000000u:0)|(i&8?0x80000000u:0);
        int valid=(f==19||f==39||f==44||f==53)&&n==1&&bits!=2;
        assert(wh_depth_reference_query_flags(f,n,bits)==valid);
        assert(!wh_depth_reference_query_flags(f,n,bits|0x40000000u));
        assert(!wh_depth_reference_query_flags(f,n,(bits&~0x00300000u)|0x00100000u));
        assert(!wh_depth_reference_query_flags(f,n,bits|8u));
        if(valid){
            if(bits==0x04800002u){
#if defined(WH_ENABLE_OPAQUE_DEPTH_HINT) && WH_ENABLE_OPAQUE_DEPTH_HINT == 1
                assert(wh_depth_attachment_flags(f,n,bits)==2);
#else
                assert(wh_depth_attachment_flags(f,n,bits)==UINT32_MAX);
#endif
            }else if(bits!=0x00800002u)assert(wh_depth_attachment_flags(f,n,bits)==UINT32_MAX);
            queries++;
        }
    }
    assert(queries==124);
    assert(wh_depth_attachment_flags(20,1,0x04800002u)==UINT32_MAX);
    assert(wh_depth_attachment_flags(19,2,0x04800002u)==UINT32_MAX);
    assert(wh_depth_attachment_flags(19,1,0x04800006u)==UINT32_MAX);
    assert(wh_depth_attachment_flags(19,1,0x0480000au)==UINT32_MAX);
    assert(wh_depth_attachment_flags(19,1,0x84800002u)==UINT32_MAX);
    printf("V07 DEPTH_REFERENCE_QUERY_POLICY PASS profiles=%u unsupported_storage_preserved=1\n",queries);
    printf("V07 DEPTH_ATTACHMENT_POLICY PASS cases=%u\n",count);
    return 0;
}
