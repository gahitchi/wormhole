/* SPDX-License-Identifier: GPL-3.0-only */
#include "native-provider-v1.h"
#include <stdio.h>
#include <string.h>

static void le32(uint8_t *p, uint32_t v) {
    for (unsigned i=0;i<4;i++) p[i]=(uint8_t)(v>>(8*i));
}
static int all(const uint8_t *p,size_t n,uint8_t v) {
    for(size_t i=0;i<n;i++) if(p[i]!=v) return 0;
    return 1;
}
int main(int argc,char **argv) {
    if(argc!=2 && argc!=3) return 1;
    const uint8_t *dir=(const uint8_t *)argv[1];
    size_t dn=strlen(argv[1]);
    uint32_t r[][8]={
        {1,1,16},{1,2,256},{3,1},{4,1,1},{5,2,2,1},{6,3,4},
        {7,2,0,2,0,256,8,8},
        {20,1,1,0,1024},{23,1,1,0,16,0x11223344},
        {20,1,2,0,4},{9,1,2},{10,1,3},{13,1,2,0},
        {14,1,0xff00ff00},{26,1},{30,1},{31,1},
        {40,1,0,16},{40,2,0,256}
    };
    enum { N=sizeof(r)/sizeof(r[0]) };
    uint8_t wire[12+N*32],out[272];
    le32(wire,0x5748434c);le32(wire+4,1);le32(wire+8,N);
    for(size_t i=0;i<N;i++)for(size_t j=0;j<8;j++)
        le32(wire+12+i*32+j*4,r[i][j]);
    if(wh_native_abi_version()!=1)return 2;
    memset(out,0xa5,sizeof(out));
    if(wh_native_execute_v1(wire,sizeof(wire),dir,dn,out,sizeof(out)-1)!=-2
       || !all(out,sizeof(out),0xa5))return 3;
    uint8_t saved=wire[0];wire[0]=0;
    if(wh_native_execute_v1(wire,sizeof(wire),dir,dn,out,sizeof(out))!=-1
       || !all(out,sizeof(out),0xa5))return 4;
    wire[0]=saved;
    if(wh_native_execute_v1(NULL,sizeof(wire),dir,dn,out,sizeof(out))!=-1
       || !all(out,sizeof(out),0xa5))return 5;
    if(argc==3){
        if(wh_native_execute_v1(wire,sizeof(wire),dir,dn,out,sizeof(out))!=-3
           || !all(out,sizeof(out),0xa5))return 6;
        puts("V06A MUTATION PASS unchanged=272");
        return 0;
    }
    for(unsigned run=0;run<2;run++){
        uint32_t v=run?0x88776655:0x11223344;
        le32(wire+12+8*32+5*4,v);
        memset(out,0xa5,sizeof(out));
        if(wh_native_execute_v1(wire,sizeof(wire),dir,dn,out,sizeof(out)))return 7;
        uint8_t expected[4];le32(expected,v);
        for(unsigned i=0;i<16;i+=4)if(memcmp(out+i,expected,4))return 8;
        const uint8_t green[4]={0,255,0,255};
        for(unsigned i=16;i<sizeof(out);i+=4)if(memcmp(out+i,green,4))return 9;
    }
    puts("V06A PROVIDER PASS calls=2 checked_bytes=544 negative_controls=3");
    if(wh_native_session_abi_version()!=2)return 10;
    uint64_t id=0,t=0;
    if(wh_native_open_v2(dir,dn,64,&id)!=-1||id!=0)return 11;
    if(wh_native_open_v2(dir,dn,0,&id)||!id)return 12;
    if(wh_native_timeline_v2(id,&t)||t!=1)return 13;
    for(unsigned run=0;run<3;run++){
        uint32_t v=0x44332211+run;
        le32(wire+12+8*32+5*4,v);
        memset(out,0xa5,sizeof(out));
        if(wh_native_submit_v2(id,wire,sizeof(wire),out,sizeof(out)-1)!=-2
           || !all(out,sizeof(out),0xa5))return 14;
        if(wh_native_submit_v2(id,wire,sizeof(wire),out,sizeof(out)))return 15;
        if(wh_native_timeline_v2(id,&t)||t!=2+run)return 16;
        uint8_t expected[4];le32(expected,v);
        for(unsigned i=0;i<16;i+=4)if(memcmp(out+i,expected,4))return 17;
        const uint8_t green[4]={0,255,0,255};
        for(unsigned i=16;i<sizeof(out);i+=4)if(memcmp(out+i,green,4))return 18;
    }
    uint64_t a=0,b=0,c=0;
    uint8_t bytes[64],seed[16];
    memset(seed,0x6a,sizeof(seed));
    if(wh_native_buffer_create_v2(id,64,&a)||wh_native_buffer_create_v2(id,64,&b)||a==b)return 23;
    if(wh_native_buffer_create_v2(id,16*1024*1024,&c)!=-2||c!=0)return 24;
    if(wh_native_buffer_read_v2(id,a,0,bytes,64)||!all(bytes,64,0))return 25;
    if(wh_native_buffer_write_v2(id,a,0,seed,16))return 26;
    if(wh_native_buffer_fill_v2(id,a,16,48,0x22222222))return 27;
    /* A rejected second record must not perform the valid first one. */
    uint8_t batch[80]={0};
    uint64_t records[10]={a,0,b,0,32,a,32,b,32,36};
    for(unsigned i=0;i<10;i++)for(unsigned j=0;j<8;j++)batch[i*8+j]=(uint8_t)(records[i]>>(j*8));
    if(wh_native_buffer_copy_many_v2(id,batch,80)!=-1)return 37;
    if(wh_native_buffer_read_v2(id,b,0,bytes,64)||!all(bytes,64,0))return 38;
    if(wh_native_timeline_v2(id,&t)||t!=5)return 39;
    batch[72]=32;
    if(wh_native_buffer_copy_many_v2(id,batch,80))return 28;
    if(wh_native_buffer_read_v2(id,b,0,bytes,64)||!all(bytes,16,0x6a)||!all(bytes+16,48,0x22))return 29;
    if(wh_native_timeline_v2(id,&t)||t!=6)return 30;
    if(wh_native_buffer_copy_v2(id,b,0,b,4,32)!=-1||wh_native_buffer_fill_v2(id,b,4,64,0)!=-1)return 31;
    if(wh_native_buffer_destroy_v2(id,a)||wh_native_buffer_destroy_v2(id,a)!=-1)return 32;
    memset(bytes,0xa5,sizeof(bytes));
    if(wh_native_buffer_read_v2(id,a,0,bytes,64)!=-1||!all(bytes,64,0xa5))return 33;
    if(wh_native_buffer_create_v2(id,64,&c)||c==a||c==b)return 34;
    if(wh_native_buffer_read_v2(id,c,0,bytes,64)||!all(bytes,64,0))return 35;
    if(wh_native_timeline_v2(id,&t)||t!=6)return 36;
    puts("V06C BUFFER PASS gpu_submissions=2 persistent_bytes=64 stale_rejected=1");
    uint64_t image=0;
    if(wh_native_image_create_v2(id,3,2,&image)||!image)return 40;
    uint64_t image_words[12]={1,image,0,0x3f800000,0,0x3f800000,2,image,b,0,16,0};
    uint8_t image_batch[96];
    for(unsigned i=0;i<12;i++)for(unsigned j=0;j<8;j++)image_batch[8*i+j]=(uint8_t)(image_words[i]>>(8*j));
    if(wh_native_image_batch_v2(id,image_batch+48,48)!=-1)return 41;
    if(wh_native_image_batch_v2(id,image_batch,48))return 42;
    if(wh_native_image_batch_v2(id,image_batch+48,48))return 43;
    if(wh_native_buffer_read_v2(id,b,0,bytes,32))return 44;
    for(unsigned y=0;y<2;y++)for(unsigned x=0;x<3;x++){
        const uint8_t green[4]={0,255,0,255};
        if(memcmp(bytes+y*16+x*4,green,4))return 45;
    }
    if(!all(bytes+12,4,0x6a)||!all(bytes+28,4,0x22))return 46;
    if(wh_native_timeline_v2(id,&t)||t!=8)return 47;
    if(wh_native_image_destroy_v2(id,image)||wh_native_image_destroy_v2(id,image)!=-1)return 48;
    puts("V06G IMAGE PASS persistent_pixels=6 gpu_submissions=2 padding_preserved=1");
    uint64_t heap=0,pa=0,pb=0,bad=123;
    if(wh_native_heap_create_v2(id,131072,&heap)||!heap)return 50;
    if(wh_native_placed_create_v2(id,heap,0,64,&pa)||wh_native_placed_create_v2(id,heap,65536,64,&pb))return 51;
    if(wh_native_placed_create_v2(id,heap,0,64,&bad)!=-1||bad!=123||
       wh_native_placed_create_v2(id,heap,4,64,&bad)!=-1||bad!=123||
       wh_native_placed_create_v2(id,heap,131072,64,&bad)!=-1||bad!=123)return 52;
    memset(bytes,0x3c,64);
    if(wh_native_buffer_write_v2(id,c,0,bytes,64))return 53;
    if(wh_native_buffer_read_v2(id,heap,0,bytes,64)!=-1||!all(bytes,64,0x3c)||
       wh_native_buffer_destroy_v2(id,heap)!=-1||wh_native_buffer_write_v2(id,pa,0,bytes,64)!=-1||
       wh_native_buffer_copy_v2(id,c,0,heap,0,64)!=-1)return 54;
    if(wh_native_heap_destroy_v2(id,heap)||wh_native_heap_destroy_v2(id,heap)!=-1||
       wh_native_placed_create_v2(id,heap,0,64,&bad)!=-1||bad!=123)return 55;
    uint64_t copies[15]={c,0,pa,0,64,pa,0,pb,0,64,pb,0,b,0,68};
    uint8_t packet[120];
    for(unsigned i=0;i<15;i++)for(unsigned j=0;j<8;j++)packet[i*8+j]=(uint8_t)(copies[i]>>(j*8));
    if(wh_native_buffer_copy_many_v2(id,packet,120)!=-1||wh_native_timeline_v2(id,&t)||t!=8)return 56;
    packet[112]=64;
    if(wh_native_buffer_copy_many_v2(id,packet,120)||wh_native_timeline_v2(id,&t)||t!=9)return 57;
    if(wh_native_buffer_read_v2(id,b,0,bytes,64)||!all(bytes,64,0x3c))return 58;
    if(wh_native_placed_destroy_v2(id,pa)||wh_native_placed_destroy_v2(id,pa)!=-1||
       wh_native_buffer_copy_v2(id,pa,0,b,0,64)!=-1||wh_native_placed_destroy_v2(id,pb))return 59;
    puts("V06J NATIVE HEAP PASS placed=2 allocations=1 submissions=1 stale_rejected=1");
    if(wh_native_close_v2(id))return 19;
    t=99;
    if(wh_native_timeline_v2(id,&t)!=-1||t!=99||wh_native_close_v2(id)!=-1)return 20;
    uint64_t next=0;
    if(wh_native_open_v2(dir,dn,0,&next)||next==id||!next)return 21;
    if(wh_native_close_v2(next))return 22;
    puts("V06B SESSION PASS calls=3 timeline=1->4 stale_rejected=1");
    return 0;
}
