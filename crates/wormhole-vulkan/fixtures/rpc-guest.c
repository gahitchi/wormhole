/* SPDX-License-Identifier: GPL-3.0-only */
#include "rpc-client.h"
#include <stdio.h>
#include <string.h>
#include <stdlib.h>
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
    /* Private scratch path uses the same wire contract. Disable the
     * arena for this read to exercise direct socket reception. */
    uint8_t *saved_arena=rpc.arena;rpc.arena=NULL;
    memset(out,0xa5,sizeof(out));
    int32_t private_status=wh_rpc_call_private(&rpc,12,b,20,out,64);
    rpc.arena=saved_arena;
    if(private_status)return 61;
    for(unsigned i=0;i<64;i++)if(out[i]!=(i<16?0x71:0x3c))return 62;
    if(wh_rpc_call_private(&rpc,12,b,20,NULL,0)!=-1)return 63;
    puts("CORE PRIVATE_RPC_RECEIVE PASS bytes=64");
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
    if(getenv("WORMHOLE_NATIVE_TEST_TIMELINE_HANDOFF")){
        /* The persistent backend must re-observe the independent batch's
           completion (4), then issue strictly increasing tickets. */
        wh_put64(b,64);if(wh_rpc_call(&rpc,10,b,8,out,8))return 22;
        uint64_t d=wh_get64(out);if(!d||d==a||d==c)return 23;
        wh_put64(b,c);wh_put64(b+8,0);wh_put64(b+16,64);wh_put32(b+24,0x53535353);
        if(wh_rpc_call(&rpc,13,b,28,NULL,0))return 24;
        if(wh_rpc_call(&rpc,4,NULL,0,out,8)||wh_get64(out)!=5)return 25;
        uint8_t copy[40];
        wh_put64(copy,c);wh_put64(copy+8,0);wh_put64(copy+16,d);wh_put64(copy+24,0);wh_put64(copy+32,64);
        if(wh_rpc_call(&rpc,32,copy,sizeof(copy),out,8)||wh_get64(out)!=6)return 26;
        if(getenv("WORMHOLE_NATIVE_TEST_METADATA_SCHEDULING")){
            uint8_t query[12],requirements[16],again[16],layout[128];
            wh_put32(query,4);wh_put32(query+4,4);wh_put32(query+8,28);
            if(wh_rpc_call(&rpc,53,query,sizeof(query),requirements,sizeof(requirements)))return 44;
            uint64_t size=wh_get64(requirements),alignment=wh_get64(requirements+8);
            if(!size||!alignment||(alignment&(alignment-1))||size%alignment)return 45;
            wh_put32(query,0);memset(again,0xa5,sizeof(again));
            if(wh_rpc_call(&rpc,53,query,sizeof(query),again,sizeof(again))!=-1)return 46;
            for(unsigned i=0;i<sizeof(again);i++)if(again[i]!=0xa5)return 47;
            memset(layout,0x39,sizeof(layout));uint8_t malformed[4]={0};
            if(wh_rpc_call(&rpc,41,malformed,sizeof(malformed),layout,sizeof(layout))!=-1)return 48;
            for(unsigned i=0;i<sizeof(layout);i++)if(layout[i]!=0x39)return 49;
            wh_put32(query,4);
            if(wh_rpc_call(&rpc,53,query,sizeof(query),again,sizeof(again))||memcmp(requirements,again,sizeof(again)))return 50;
            if(wh_rpc_call(&rpc,4,NULL,0,out,8)||wh_get64(out)<5||wh_get64(out)>6)return 51;
            puts("V06 METADATA SCHEDULING PASS queries=4 invalid_unchanged=2 timeline_range=5..6");
        }
        wh_put64(b,7);if(wh_rpc_call(&rpc,33,b,8,NULL,0)!=-1)return 27;
        wh_put64(b,0);if(wh_rpc_call(&rpc,33,b,8,NULL,0)!=-1)return 28;
        wh_put64(b,5);if(wh_rpc_call(&rpc,33,b,8,NULL,0))return 29;
        wh_put64(b,6);if(wh_rpc_call(&rpc,33,b,8,NULL,0)||wh_rpc_call(&rpc,33,b,8,NULL,0))return 30;
        wh_put64(b,d);wh_put64(b+8,0);wh_put32(b+16,64);
        if(wh_rpc_call(&rpc,12,b,20,out,64))return 31;
        for(unsigned i=0;i<64;i++)if(out[i]!=0x53)return 32;
        /* Hand off to the batch backend while a new copy is outstanding.
           The host must drain it first and re-observe after the handoff. */
        if(wh_rpc_call(&rpc,32,copy,sizeof(copy),out,8)||wh_get64(out)!=7)return 33;
        memset(render,0xa5,sizeof(render));
        if(wh_rpc_call(&rpc,3,packet,sizeof(packet),render,272))return 34;
        for(unsigned i=0;i<16;i+=4)if(memcmp(render+i,twelve,4))return 35;
        for(unsigned i=16;i<272;i+=4)if(memcmp(render+i,green,4))return 36;
        if(wh_rpc_call(&rpc,4,NULL,0,out,8)||wh_get64(out)!=8)return 37;
        wh_put64(b,8);if(wh_rpc_call(&rpc,33,b,8,NULL,0))return 38;
        wh_put64(b,d);wh_put64(b+8,0);wh_put64(b+16,64);wh_put32(b+24,0x61616161);
        if(wh_rpc_call(&rpc,13,b,28,NULL,0))return 39;
        if(wh_rpc_call(&rpc,4,NULL,0,out,8)||wh_get64(out)!=9)return 40;
        wh_put64(b,d);wh_put64(b+8,0);wh_put32(b+16,64);
        if(wh_rpc_call(&rpc,12,b,20,out,64))return 41;
        for(unsigned i=0;i<64;i++)if(out[i]!=0x61)return 42;
        wh_put64(b,d);if(wh_rpc_call(&rpc,15,b,8,NULL,0))return 43;
        puts("V06 TIMELINE HANDOFF PASS timeline=1->9 async=2 stale_wait=1 future_rejected=1 repeated_wait=1");
    }
    if(wh_rpc_call(&rpc,2,NULL,0,NULL,0))return 21;
    wh_rpc_disconnect(&rpc);
    puts("V06E PE RPC PASS bytes=64 batch_bytes=272 timeline=4 stale_rejected=1");
    return 0;
}
