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
    printf("V07 DEPTH_ATTACHMENT_POLICY PASS cases=%u\n",count);
    return 0;
}
