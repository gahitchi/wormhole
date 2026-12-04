// SPDX-License-Identifier: GPL-3.0-only
#include "../../guest/ordered-async-policy.h"
#include <assert.h>
#include <stdio.h>
int main(void){
    const unsigned admitted=(1u<<0)|(1u<<1)|(1u<<2)|(1u<<4)|(1u<<5)|(1u<<7)|(1u<<8)|(1u<<9)|(1u<<10)|(1u<<13)|(1u<<14)|(1u<<15);
    for(unsigned op=0;op<128;op++)assert(wh_async_image_op(op)==(op<16?!!(admitted&(1u<<op)):0));
    for(unsigned m=0;m<256;m++){
        int got=wh_async_ordered_allowed(!!(m&1),!!(m&2),!!(m&4),!!(m&8),!!(m&16),!!(m&32),!!(m&64),!!(m&128));
        assert(got==(m==15));
    }
    puts("CORE GUEST_ASYNC_POLICY PASS image_ops=128 combinations=256");
    return 0;
}
