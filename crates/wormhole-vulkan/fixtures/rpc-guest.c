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
    /* A second, independent command stream exercises direct RDNA2 scalar
     * compute plus actual native rasterization across the same PE channel. */
    const uint32_t r[][8]={
        {1,1,16},{1,2,256},{3,1},{4,1,1},{5,1,1,1},{5,2,2,1},
        {6,1,1,0x80008500,0xbf810000},{6,2,4},
        {7,1,0,1,0,16},{7,2,0,2,0,256,8,8},
        {20,1,1,0,1024},{23,1,1,0,16,7},{20,1,1,1024,8},
        {9,1,1},{10,1,1},{11,1,1},{12,1,0},{25,1,4,1,1},
        {20,1,2,0,4},{9,1,2},{10,1,2},{13,1,2,0},
        {14,1,0xff00ff00},{26,1},{30,1},{31,1},{40,1,0,16},{40,2,0,256}
    };
    enum {N=sizeof(r)/sizeof(r[0])};
    uint8_t packet[16+N*32],render[272];
    wh_put32(packet,271);wh_put32(packet+4,0x5748434c);wh_put32(packet+8,1);wh_put32(packet+12,N);
    for(unsigned i=0;i<N;i++)for(unsigned j=0;j<8;j++)wh_put32(packet+16+i*32+j*4,r[i][j]);
    memset(render,0xa5,sizeof(render));
    if(wh_rpc_call(&rpc,3,packet,sizeof(packet),render,271)!=-2)return 15;
    for(unsigned i=0;i<sizeof(render);i++)if(render[i]!=0xa5)return 16;
    wh_put32(packet,272);
    if(wh_rpc_call(&rpc,3,packet,sizeof(packet),render,272))return 17;
    const uint8_t twelve[4]={12,0,0,0},green[4]={0,255,0,255};
    for(unsigned i=0;i<16;i+=4)if(memcmp(render+i,twelve,4))return 18;
    for(unsigned i=16;i<272;i+=4)if(memcmp(render+i,green,4))return 19;
    if(wh_rpc_call(&rpc,4,NULL,0,out,8)||wh_get64(out)!=4)return 20;
    if(wh_rpc_call(&rpc,2,NULL,0,NULL,0))return 21;
    wh_rpc_disconnect(&rpc);
    puts("V06E PE RPC PASS bytes=64 batch_bytes=272 timeline=4 stale_rejected=1");
    return 0;
}
