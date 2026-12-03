/* SPDX-License-Identifier: GPL-3.0-only */
#include "xbox-native-provider.c"
#define CHECK(x) do{if(!(x)){fprintf(stderr,"SAMPLER CONTROL FAIL line=%d %s\n",__LINE__,#x);return 1;}}while(0)
static uint32_t bits(float f){uint32_t w;memcpy(&w,&f,4);return w;}
static void WINAPI nofree(void *p,uint64_t a){(void)p;(void)a;}
int main(void){
    uint32_t w[21]={0},r[8],expect[8]={0};
    w[1]=1;w[2]=1;w[3]=1;w[6]=1;w[7]=2;w[8]=3;w[10]=bits(15);w[13]=1;w[16]=1;
    CHECK(!retail_sampler_record(w,r));expect[0]=136;expect[1]=3840u<<12;expect[2]=(1u<<26)|(1u<<29);CHECK(!memcmp(r,expect,32));
    w[1]=2;w[2]=2;w[3]=2;w[6]=4;w[7]=4;w[8]=4;w[9]=bits(1.5f);w[10]=bits(4);w[11]=bits(-0.5f);w[12]=bits(0.25f);w[16]=4;w[20]=bits(1);
    CHECK(!retail_sampler_record(w,r));CHECK(r[0]==(6u|(6u<<3)|(6u<<6)|(3u<<12)));CHECK(r[1]==(384u|(1024u<<12)));CHECK(r[2]==(0x3fc0u|(1u<<20)|(1u<<22)|(2u<<26)|(1u<<29)));CHECK(r[3]==0x40000000u);
    w[1]=3;w[2]=3;w[13]=16;CHECK(!retail_sampler_record(w,r));CHECK(((r[0]>>9)&7)==4);CHECK(((r[2]>>20)&15)==15);
    uint32_t saved[8];memcpy(saved,r,32);
    CHECK(retail_sampler_record(NULL,r));w[1]=4;CHECK(retail_sampler_record(w,r));w[1]=3;
    w[2]=1;CHECK(retail_sampler_record(w,r));w[2]=3;
    w[5]=3;CHECK(retail_sampler_record(w,r));w[5]=0;
    w[6]=0;CHECK(retail_sampler_record(w,r));w[6]=4;
    w[9]=bits(5);CHECK(retail_sampler_record(w,r));w[9]=bits(1.5f);
    w[17]=bits(0.25f);CHECK(retail_sampler_record(w,r));w[17]=0;
    w[13]=3;CHECK(retail_sampler_record(w,r));w[13]=16;
    CHECK(!memcmp(r,saved,32));
    Device d={0};Heap h={0};_Alignas(32) uint32_t arena[24];memset(arena,0xa5,sizeof(arena));
    InitializeSRWLock(&d.heap_lock);d.heaps=&h;h.desc.Type=D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER;h.desc.NumDescriptors=3;h.base=(uintptr_t)arena;h.free_arena=nofree;
    D3D12_CPU_DESCRIPTOR_HANDLE dst={.ptr=(SIZE_T)(uintptr_t)(arena+8)};
    CHECK(!retail_store_sampler(&d,dst,r));CHECK(!memcmp(arena+8,r,32));
    for(unsigned i=0;i<8;i++){CHECK(arena[i]==0xa5a5a5a5u);CHECK(arena[16+i]==0xa5a5a5a5u);}
    dst.ptr++;CHECK(retail_store_sampler(&d,dst,r));dst.ptr--;h.desc.Type=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;CHECK(retail_store_sampler(&d,dst,r));
    CHECK(!memcmp(arena+8,r,32));
    puts("V07 SAMPLER X PASS profiles=3 invalid=10 guarded_write=1 execution_qualified=0");return 0;
}
