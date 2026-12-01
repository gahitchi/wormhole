/* SPDX-License-Identifier: GPL-3.0-only */
#include "rpc-client.h"
#include <stdio.h>
#include <string.h>
int main(void){
    WhRpc rpc;
    if(!wh_rpc_connect(&rpc))return 1;
    uint8_t b[80]={0},out[64];uint64_t a,c;
    if(wh_rpc_call(&rpc,1,b,4,NULL,0))return 2;
    wh_put64(b,64);
    if(wh_rpc_call(&rpc,10,b,8,out,8))return 3;
    a=wh_get64(out);
    if(wh_rpc_call(&rpc,10,b,8,out,8))return 4;
    c=wh_get64(out);if(!a||!c||a==c)return 5;
    wh_put64(b,a);wh_put64(b+8,0);memset(b+16,0x71,16);
    if(wh_rpc_call(&rpc,11,b,32,NULL,0))return 6;
    wh_put64(b,a);wh_put64(b+8,16);wh_put64(b+16,48);wh_put32(b+24,0x3c3c3c3c);
    if(wh_rpc_call(&rpc,13,b,28,NULL,0))return 7;
    wh_put64(b,a);wh_put64(b+8,0);wh_put64(b+16,c);wh_put64(b+24,0);wh_put64(b+32,64);
    if(wh_rpc_call(&rpc,14,b,40,NULL,0))return 8;
    wh_put64(b,c);wh_put64(b+8,0);wh_put32(b+16,64);
    if(wh_rpc_call(&rpc,12,b,20,out,64))return 9;
    for(unsigned i=0;i<64;i++)if(out[i]!=(i<16?0x71:0x3c))return 10;
    if(wh_rpc_call(&rpc,4,NULL,0,out,8)||wh_get64(out)!=3)return 11;
    wh_put64(b,a);if(wh_rpc_call(&rpc,15,b,8,NULL,0))return 12;
    wh_put64(b,a);wh_put64(b+8,0);wh_put32(b+16,64);memset(out,0xa5,64);
    if(wh_rpc_call(&rpc,12,b,20,out,64)!=-1)return 13;
    for(unsigned i=0;i<64;i++)if(out[i]!=0xa5)return 14;
    if(wh_rpc_call(&rpc,2,NULL,0,NULL,0))return 15;
    wh_rpc_disconnect(&rpc);
    puts("V06E PE RPC PASS bytes=64 timeline=3 stale_rejected=1");
    return 0;
}
