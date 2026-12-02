/* SPDX-License-Identifier: GPL-3.0-only */
#include "rpc-client.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#define N (1024u*1024u)
#define CHECK(x) do{if(!(x)){fprintf(stderr,"failed at line %d\n",__LINE__);return 1;}}while(0)
int main(void){
    WhRpc rpc;CHECK(wh_rpc_connect(&rpc)&&rpc.arena);
    uint8_t b[40]={0},id[8];
    CHECK(!wh_rpc_call(&rpc,1,b,4,NULL,0));
    wh_put64(b,N);CHECK(!wh_rpc_call(&rpc,10,b,8,id,8));uint64_t a=wh_get64(id);
    CHECK(!wh_rpc_call(&rpc,10,b,8,id,8));uint64_t c=wh_get64(id);
    uint8_t *upload=malloc(N+16),*out=malloc(N);CHECK(upload&&out);
    wh_put64(upload,a);wh_put64(upload+8,0);
    for(unsigned i=0;i<N;i++)upload[i+16]=(uint8_t)((i*17u)^(i>>8));
    CHECK(!wh_rpc_call(&rpc,11,upload,N+16,NULL,0));
    wh_put64(b,a);wh_put64(b+8,0);wh_put64(b+16,c);wh_put64(b+24,0);wh_put64(b+32,N);
    CHECK(!wh_rpc_call(&rpc,14,b,40,NULL,0));
    wh_put64(b,c);wh_put64(b+8,0);wh_put32(b+16,N);
    CHECK(!wh_rpc_call(&rpc,12,b,20,out,N)&&!memcmp(out,upload+16,N));
    wh_put64(b+8,4);memset(out,0xa5,N);
    CHECK(wh_rpc_call(&rpc,12,b,20,out,N)==-1);
    for(unsigned i=0;i<N;i++)CHECK(out[i]==0xa5);
    if(getenv("WORMHOLE_NATIVE_TEST_RPC_HOTPATHS")){
        uint8_t *saved=rpc.arena;
        const unsigned sizes[]={4,256,257,4096,N,64,N};
        for(unsigned mode=0;mode<2;mode++){
            // Exercise the same wire contract with and without the arena.
            // Restore the owned mapping before disconnecting.
            rpc.arena=mode?saved:NULL;
            for(unsigned pass=0;pass<sizeof(sizes)/sizeof(sizes[0]);pass++){
                unsigned size=sizes[pass];
                wh_put64(upload,a);wh_put64(upload+8,0);
                for(unsigned i=0;i<size;i++)upload[i+16]=(uint8_t)(i*31u+pass*17u+mode);
                CHECK(!wh_rpc_call(&rpc,11,upload,size+16,NULL,0));
                wh_put64(b,a);wh_put64(b+8,0);wh_put32(b+16,size);
                memset(out,0xa5,size);
                CHECK(!wh_rpc_call(&rpc,12,b,20,out,size));
                CHECK(!memcmp(out,upload+16,size));
                wh_put64(b+8,N);memset(out,0x39,size);
                CHECK(wh_rpc_call(&rpc,12,b,20,out,size)==-1);
                for(unsigned i=0;i<size;i++)CHECK(out[i]==0x39);
            }
        }
        rpc.arena=saved;
        puts("V06 RPC HOTPATH PASS modes=2 sizes=7 invalid_unchanged=14");
        /* Direct upload takes payload rather than a concatenated packet.
           Verify nonzero offsets and rejected writes through both paths. */
        for(unsigned mode=0;mode<2;mode++){
            rpc.arena=mode?saved:NULL;
            memset(upload+16,0x6d,N);
            CHECK(!wh_rpc_upload(&rpc,a,0,upload+16,N));
            for(unsigned i=0;i<257;i++)upload[16+i]=(uint8_t)(i^mode);
            CHECK(!wh_rpc_upload(&rpc,a,31,upload+16,257));
            CHECK(wh_rpc_upload(&rpc,a,N-4,upload+16,257)==-1);
            CHECK(wh_rpc_upload(&rpc,a,0,upload+16,0)==-1);
            CHECK(wh_rpc_upload(&rpc,a,0,NULL,1)==-1);
            CHECK(wh_rpc_upload(&rpc,a,0,upload+16,16u*1024u*1024u+1)==-1);
            wh_put64(b,a);wh_put64(b+8,0);wh_put32(b+16,N);
            CHECK(!wh_rpc_call(&rpc,12,b,20,out,N));
            for(unsigned i=0;i<N;i++)CHECK(out[i]==(i>=31&&i<288?upload[16+i-31]:0x6d));
        }
        rpc.arena=saved;
        puts("V06 DIRECT UPLOAD PASS modes=2 offset=31 bytes=257 guards=exact invalid=8");
    }
    CHECK(!wh_rpc_call(&rpc,2,NULL,0,NULL,0));wh_rpc_disconnect(&rpc);
    free(out);free(upload);
    puts("V06M SHARED ARENA PASS bytes=1048576 invalid_unchanged=1");return 0;
}
