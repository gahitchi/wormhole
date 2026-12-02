/* SPDX-License-Identifier: GPL-3.0-only */
/* Independent matched workload for both baseline and optimized WHR2 peers. */
#include "rpc-client.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#define N (1024u*1024u)
#define REGIONS 512u
#define REGION_BYTES 64u
#define CHECK(x) do{if(!(x)){fprintf(stderr,"benchmark failed line=%d\n",__LINE__);return 1;}}while(0)
static int report(const char *phase,unsigned iterations,unsigned bytes,LARGE_INTEGER start,LARGE_INTEGER frequency){
    LARGE_INTEGER end;
    if(!QueryPerformanceCounter(&end)||end.QuadPart<=start.QuadPart||frequency.QuadPart<=0)return 0;
    printf("HOTPATH BENCH phase=%s iterations=%u bytes=%u ticks=%llu frequency=%llu\n",phase,iterations,bytes,
           (unsigned long long)(end.QuadPart-start.QuadPart),(unsigned long long)frequency.QuadPart);
    return 1;
}
int main(void){
    WhRpc rpc;CHECK(wh_rpc_connect(&rpc)&&rpc.arena);
    uint8_t b[40]={0},id[8];
    CHECK(!wh_rpc_call(&rpc,1,b,4,NULL,0));
    wh_put64(b,N);CHECK(!wh_rpc_call(&rpc,10,b,8,id,8));uint64_t a=wh_get64(id);
    CHECK(!wh_rpc_call(&rpc,10,b,8,id,8));uint64_t c=wh_get64(id);
    CHECK(a&&c&&a!=c);
    uint8_t *upload=malloc(N+16),*out=malloc(N),*packet=malloc(REGIONS*40);
    CHECK(upload&&out&&packet);
    uint8_t *arena=rpc.arena;
    LARGE_INTEGER freq,start;
    CHECK(QueryPerformanceFrequency(&freq));
    rpc.arena=NULL;
    wh_put64(upload,a);wh_put64(upload+8,0);
    wh_put64(b,a);wh_put64(b+8,0);wh_put32(b+16,64);
    CHECK(QueryPerformanceCounter(&start));
    for(unsigned j=0;j<256;j++){
        for(unsigned i=0;i<64;i++)upload[16+i]=(uint8_t)(i^j);
        CHECK(!wh_rpc_call(&rpc,11,upload,80,NULL,0));
        CHECK(!wh_rpc_call(&rpc,12,b,20,out,64)&&!memcmp(out,upload+16,64));
    }
    CHECK(report("socket_small",256,256*128,start,freq));
    rpc.arena=arena;
    wh_put32(b+16,N);
    CHECK(QueryPerformanceCounter(&start));
    for(unsigned j=0;j<16;j++){
        for(unsigned i=0;i<N;i++)upload[16+i]=(uint8_t)((i*17u)^(i>>8)^j);
        CHECK(!wh_rpc_call(&rpc,11,upload,N+16,NULL,0));
        CHECK(!wh_rpc_call(&rpc,12,b,20,out,N)&&!memcmp(out,upload+16,N));
    }
    CHECK(report("arena_bulk",16,16*2*N,start,freq));
    for(unsigned i=0;i<REGIONS;i++){
        uint8_t *p=packet+i*40;
        wh_put64(p,a);wh_put64(p+8,i*REGION_BYTES);
        wh_put64(p+16,c);wh_put64(p+24,i*REGION_BYTES);wh_put64(p+32,REGION_BYTES);
    }
    wh_put64(b,c);wh_put64(b+8,0);wh_put32(b+16,REGIONS*REGION_BYTES);
    CHECK(QueryPerformanceCounter(&start));
    for(unsigned j=0;j<16;j++){
        for(unsigned i=0;i<REGIONS*REGION_BYTES;i++)upload[16+i]=(uint8_t)(i^(i>>8)^j);
        CHECK(!wh_rpc_call(&rpc,11,upload,16+REGIONS*REGION_BYTES,NULL,0));
        CHECK(!wh_rpc_call(&rpc,16,packet,REGIONS*40,NULL,0));
        CHECK(!wh_rpc_call(&rpc,12,b,20,out,REGIONS*REGION_BYTES)&&!memcmp(out,upload+16,REGIONS*REGION_BYTES));
    }
    CHECK(report("copy_batch",16,16*REGIONS*REGION_BYTES,start,freq));
    /* A second workload uses equally spaced gaps. Coalescing must not
       expand copies into these gaps. Check every transferred byte and
       every untouched padding byte after each submission. */
    const unsigned extent=REGIONS*REGION_BYTES*2;
    for(unsigned i=0;i<REGIONS;i++){
        uint8_t *p=packet+i*40;
        wh_put64(p,a);wh_put64(p+8,i*REGION_BYTES*2);
        wh_put64(p+16,c);wh_put64(p+24,i*REGION_BYTES*2);wh_put64(p+32,REGION_BYTES);
    }
    wh_put64(upload,c);memset(upload+16,0xa5,extent);
    CHECK(!wh_rpc_call(&rpc,11,upload,16+extent,NULL,0));
    wh_put64(upload,a);wh_put64(b,c);wh_put32(b+16,extent);
    CHECK(QueryPerformanceCounter(&start));
    for(unsigned j=0;j<8;j++){
        for(unsigned i=0;i<extent;i++)upload[16+i]=(uint8_t)(i^(i>>8)^j);
        CHECK(!wh_rpc_call(&rpc,11,upload,16+extent,NULL,0));
        CHECK(!wh_rpc_call(&rpc,16,packet,REGIONS*40,NULL,0));
        CHECK(!wh_rpc_call(&rpc,12,b,20,out,extent));
        for(unsigned i=0;i<extent;i++){
            CHECK(out[i]==((i/REGION_BYTES)%2?0xa5:upload[16+i]));
        }
    }
    CHECK(report("copy_gapped",8,8*REGIONS*REGION_BYTES,start,freq));
    CHECK(!wh_rpc_call(&rpc,4,NULL,0,id,8)&&wh_get64(id)==25);
    wh_put64(b,a);CHECK(!wh_rpc_call(&rpc,15,b,8,NULL,0));
    wh_put64(b,c);CHECK(!wh_rpc_call(&rpc,15,b,8,NULL,0));
    CHECK(!wh_rpc_call(&rpc,2,NULL,0,NULL,0));
    wh_rpc_disconnect(&rpc);free(packet);free(out);free(upload);
    puts("HOTPATH BENCH PASS socket_roundtrips=256 arena_roundtrips=16 copy_regions=8192 gapped_regions=4096 timeline=25");
    return 0;
}
