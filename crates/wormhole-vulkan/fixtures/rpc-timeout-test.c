/* SPDX-License-Identifier: GPL-3.0-only */
#include "../../../guest/rpc-timeout.h"
#include <assert.h>
#include <stdio.h>
int main(void){
    for(uint32_t op=0;op<256;op++){
        assert(wh_rpc_response_timeout(op,0,0,0,0)==WH_RPC_NORMAL_TIMEOUT_MS);
        for(unsigned bits=1;bits<16;bits++){
            int expected=0;
            if(op==35||op==71)expected=!!(bits&1);
            if(op==67||op==93||op==100||op==102||op==104||op==107)expected=!!(bits&2);
            if(op==123)expected=!!(bits&12);
            assert(wh_rpc_response_timeout(op,bits&1,bits&2,bits&4,bits&8)==
                (expected?WH_RPC_COMPILER_TIMEOUT_MS:WH_RPC_NORMAL_TIMEOUT_MS));
        }
    }
    puts("CORE RPC_TIMEOUT_POLICY PASS opcodes=256 profiles=16");
    return 0;
}
