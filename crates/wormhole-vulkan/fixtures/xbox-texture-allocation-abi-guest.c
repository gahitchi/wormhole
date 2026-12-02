/* SPDX-License-Identifier: GPL-3.0-only */
/* Independent PE consumer: no provider sources, private structs, or
 * desktop D3D12 calls. Test the published base Xbox vtable ABI only. */
#define COBJMACROS
#include <windows.h>
#include <initguid.h>
#include <d3d12.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#define CHECK(x) do{if(!(x)){fprintf(stderr,"slot25 ABI failed line %d: %s\n",__LINE__,#x);return 1;}}while(0)
typedef void (WINAPI *Slot)(void);
typedef HRESULT (WINAPI *Factory)(void *,const void *,const GUID *,void **);
typedef ULONG (WINAPI *Release)(void *);
typedef D3D12_RESOURCE_ALLOCATION_INFO *(WINAPI *Allocation)(D3D12_RESOURCE_ALLOCATION_INFO *,void *,UINT,UINT,const D3D12_RESOURCE_DESC *);
typedef struct {
    uint64_t before[2];
    D3D12_RESOURCE_ALLOCATION_INFO value;
    uint64_t after[2];
} Guard;
_Static_assert(sizeof(D3D12_RESOURCE_ALLOCATION_INFO)==16,"allocation result ABI");
_Static_assert(sizeof(D3D12_RESOURCE_DESC)==56,"resource descriptor ABI");
static const uint64_t sentinel=UINT64_C(0xbadc0ffee0ddf00d);
static void reset(Guard *g){
    g->before[0]=g->before[1]=g->after[0]=g->after[1]=sentinel;
    g->value.SizeInBytes=0;g->value.Alignment=0;
}
static int guards(const Guard *g){
    return g->before[0]==sentinel&&g->before[1]==sentinel&&g->after[0]==sentinel&&g->after[1]==sentinel;
}
static uint64_t align_up(uint64_t n,uint64_t a){return (n+a-1)&~(a-1);}
int main(void){
    HMODULE module=LoadLibraryA("d3d12_xs_native.dll");CHECK(module);
    Factory factory=(Factory)(Slot)GetProcAddress(module,"D3D12XboxCreateDevice");CHECK(factory);
    uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};void *d=NULL;
    CHECK(factory(NULL,params,&IID_ID3D12Device,&d)==S_OK&&d);
    Slot *vt=*(Slot **)d;CHECK(vt&&vt[25]&&vt[2]);
    Allocation allocate=(Allocation)vt[25];
    D3D12_RESOURCE_DESC tex={0},buf={0};
    tex.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D;tex.Width=3840;tex.Height=2160;
    tex.DepthOrArraySize=tex.MipLevels=1;tex.Format=DXGI_FORMAT_R8G8B8A8_UNORM;tex.SampleDesc.Count=1;
    tex.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN;tex.Alignment=65536;tex.Flags=D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    buf.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER;buf.Width=65540;buf.Height=1;
    buf.DepthOrArraySize=buf.MipLevels=1;buf.SampleDesc.Count=1;buf.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    Guard g;reset(&g);
    D3D12_RESOURCE_DESC saved=tex;
    CHECK(allocate(&g.value,d,1,1,&tex)==&g.value&&guards(&g)&&!memcmp(&tex,&saved,sizeof(tex)));
    uint64_t bytes=g.value.SizeInBytes,a=g.value.Alignment;
    CHECK(bytes>=UINT64_C(33177600)&&bytes!=UINT64_MAX&&a>=65536&&!(a&(a-1))&&bytes%a==0);
    reset(&g);CHECK(allocate(&g.value,d,1,1,&buf)==&g.value&&guards(&g)&&g.value.SizeInBytes==131072&&g.value.Alignment==65536);
    D3D12_RESOURCE_DESC pair[2]={buf,tex},snapshot[2];memcpy(snapshot,pair,sizeof(pair));
    reset(&g);CHECK(allocate(&g.value,d,1,2,pair)==&g.value&&guards(&g)&&!memcmp(pair,snapshot,sizeof(pair)));
    CHECK(g.value.SizeInBytes==align_up(131072,a)+bytes&&g.value.Alignment==a);
    pair[0]=tex;pair[1]=buf;reset(&g);CHECK(allocate(&g.value,d,1,2,pair)==&g.value&&guards(&g));
    CHECK(g.value.SizeInBytes==align_up(bytes+131072,a)&&g.value.Alignment==a);
    /* Any invalid item invalidates the entire aggregate, without writes
       outside the two-field result or a partially published size. */
    pair[1].Dimension=D3D12_RESOURCE_DIMENSION_UNKNOWN;
    reset(&g);CHECK(allocate(&g.value,d,1,2,pair)==&g.value&&guards(&g)&&g.value.SizeInBytes==UINT64_MAX&&g.value.Alignment==0);
    reset(&g);CHECK(allocate(&g.value,d,1,0,NULL)==&g.value&&guards(&g)&&g.value.SizeInBytes==UINT64_MAX&&g.value.Alignment==0);
    reset(&g);CHECK(allocate(&g.value,d,2,1,&tex)==&g.value&&guards(&g)&&g.value.SizeInBytes==UINT64_MAX&&g.value.Alignment==0);
    CHECK(allocate(NULL,d,1,1,&tex)==NULL);
    printf("V07 SLOT25 ABI PASS external_dll=1 result_guard=1 input_immutable=1 mixed_order=2 invalid=4 bytes=%llu alignment=%llu\n",(unsigned long long)bytes,(unsigned long long)a);
    CHECK(((Release)vt[2])(d)==0);CHECK(FreeLibrary(module));
    return 0;
}
