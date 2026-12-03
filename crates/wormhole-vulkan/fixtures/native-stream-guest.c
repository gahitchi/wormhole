/* SPDX-License-Identifier: GPL-3.0-only */
#include <windows.h>
#include <initguid.h>
#include <d3d12.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
typedef void (WINAPI *Slot)(void);
#define AT(o,n,T) ((T)((*(Slot **)(o))[n]))
typedef HRESULT (WINAPI *Factory)(void *,const void *,const GUID *,void **);
typedef HRESULT (WINAPI *Query)(void *,const GUID *,void **);
typedef ULONG (WINAPI *Release)(void *);
typedef HRESULT (WINAPI *CreateRes)(void *,const D3D12_HEAP_PROPERTIES *,D3D12_HEAP_FLAGS,const D3D12_RESOURCE_DESC *,D3D12_RESOURCE_STATES,const D3D12_CLEAR_VALUE *,const GUID *,void **);
typedef HRESULT (WINAPI *CreateQueue)(void *,const D3D12_COMMAND_QUEUE_DESC *,const GUID *,void **);
typedef HRESULT (WINAPI *CreateAlloc)(void *,D3D12_COMMAND_LIST_TYPE,const GUID *,void **);
typedef HRESULT (WINAPI *CreateList)(void *,const uint32_t *,void *,void *,const GUID *,void **);
typedef HRESULT (WINAPI *CreateHeap)(void *,const D3D12_DESCRIPTOR_HEAP_DESC *,const GUID *,void **);
typedef SIZE_T (WINAPI *CpuHandle)(void *);
typedef void (WINAPI *CreateRtv)(void *,void *,const D3D12_RENDER_TARGET_VIEW_DESC *,D3D12_CPU_DESCRIPTOR_HANDLE);
typedef void (WINAPI *ClearRtv)(void *,D3D12_CPU_DESCRIPTOR_HANDLE,const FLOAT *,UINT,const RECT *);
typedef void (WINAPI *Barrier)(void *,UINT,const D3D12_RESOURCE_BARRIER *);
typedef void (WINAPI *TextureCopy)(void *,const D3D12_TEXTURE_COPY_LOCATION *,UINT,UINT,UINT,const D3D12_TEXTURE_COPY_LOCATION *,const D3D12_BOX *);
typedef HRESULT (WINAPI *CreateFence)(void *,uint64_t,D3D12_FENCE_FLAGS,const GUID *,void **);
typedef HRESULT (WINAPI *Map)(void *,UINT,const D3D12_RANGE *,void **);
typedef void (WINAPI *Unmap)(void *,UINT,const D3D12_RANGE *);
typedef HRESULT (WINAPI *NoArg)(void *);
typedef HRESULT (WINAPI *ResetList)(void *,void *,void *);
typedef void (WINAPI *Copy)(void *,void *,uint64_t,void *,uint64_t,uint64_t);
typedef void (WINAPI *Execute)(void *,UINT,void *const *);
typedef HRESULT (WINAPI *QueueFence)(void *,void *,uint64_t);
typedef uint64_t (WINAPI *Completed)(void *);
typedef HRESULT (WINAPI *Event)(void *,uint64_t,HANDLE);
typedef D3D12_RESOURCE_DESC *(WINAPI *Desc)(void *,D3D12_RESOURCE_DESC *);
#include <stdlib.h>
typedef HRESULT (WINAPI *CreateRoot)(void *,UINT,const void *,SIZE_T,const GUID *,void **);
typedef HRESULT (WINAPI *CreatePso)(void *,const D3D12_GRAPHICS_PIPELINE_STATE_DESC *,UINT,const void *,const GUID *,void **);
typedef void (WINAPI *Bind)(void *,void *);
typedef void (WINAPI *Topology)(void *,UINT);
typedef void (WINAPI *Viewport)(void *,UINT,const D3D12_VIEWPORT *);
typedef void (WINAPI *Scissors)(void *,UINT,const RECT *);
typedef void (WINAPI *Targets)(void *,UINT,const D3D12_CPU_DESCRIPTOR_HANDLE *,BOOL,const D3D12_CPU_DESCRIPTOR_HANDLE *);
typedef void (WINAPI *Constants)(void *,UINT,UINT,const void *,UINT);
typedef void (WINAPI *Draw)(void *,UINT,UINT,UINT,UINT);
#define CHECK(x) do { if(!(x)){fprintf(stderr,"failed at line %d\n",__LINE__);return 1;} } while(0)
static size_t read_file(const char *name,uint8_t *b,size_t max){
    FILE *f=fopen(name,"rb");if(!f)return 0;size_t n=fread(b,1,max,f);int ok=feof(f)&&!ferror(f);fclose(f);return ok?n:0;
}
static void record_draw(void *l,void *root,void *pso,D3D12_CPU_DESCRIPTOR_HANDLE h,RECT clip,const float *c){
    D3D12_VIEWPORT vp={0,0,8,8,0,1};
    AT(l,25,Bind)(l,pso);AT(l,34,Bind)(l,root);AT(l,20,Topology)(l,4);
    AT(l,21,Viewport)(l,1,&vp);AT(l,22,Scissors)(l,1,&clip);AT(l,50,Targets)(l,1,&h,FALSE,NULL);
    AT(l,40,Constants)(l,0,2,c,0);AT(l,40,Constants)(l,0,2,c+2,2);
    AT(l,12,Draw)(l,3,1,0,0);
}
/* Construct the real native pipeline through slot 86, not slot 60. */
typedef HRESULT (WINAPI *CreateStream)(void *,const void *,const GUID *,void **);
typedef struct { SIZE_T bytes; const void *data; } StreamDesc;
static void stream_add(uint8_t *b,size_t *n,UINT tag,const void *payload,size_t len,size_t align){
    size_t off=(4+align-1)&~(align-1),record=(off+len+7)&~(size_t)7;
    memset(b+*n,0,record);memcpy(b+*n,&tag,4);memcpy(b+*n+off,payload,len);*n+=record;
}
static HRESULT WINAPI create_via_stream(void *d,const D3D12_GRAPHICS_PIPELINE_STATE_DESC *p,UINT extensions,const void *ext,const GUID *iid,void **out){
    if(extensions||ext)return E_NOTIMPL;
    uint64_t words[128]={0};uint8_t *b=(uint8_t*)words;size_t n=0;
#define ADD(tag,x) stream_add(b,&n,tag,&(x),sizeof(x),__alignof__(x))
    ADD(0,p->pRootSignature);ADD(1,p->VS);ADD(2,p->PS);ADD(8,p->BlendState);ADD(9,p->SampleMask);ADD(10,p->RasterizerState);ADD(11,p->DepthStencilState);ADD(14,p->PrimitiveTopologyType);
    struct { DXGI_FORMAT formats[8];UINT count; } rt;memcpy(rt.formats,p->RTVFormats,sizeof(rt.formats));rt.count=p->NumRenderTargets;ADD(15,rt);ADD(16,p->DSVFormat);ADD(17,p->SampleDesc);ADD(18,p->NodeMask);ADD(20,p->Flags);
    D3D12_SHADER_BYTECODE empty={0};ADD(6,empty);
#undef ADD
    StreamDesc desc={n,b};CreateStream make=AT(d,86,CreateStream);
    static int negatives_done;
    if(!negatives_done){
        void *bad=(void*)1;StreamDesc invalid={n-1,b};
        if(make(d,&invalid,iid,&bad)!=E_INVALIDARG||bad)return E_FAIL;
        invalid=(StreamDesc){n,b+1};bad=(void*)1;if(make(d,&invalid,iid,&bad)!=E_INVALIDARG||bad)return E_FAIL;
        invalid=(StreamDesc){0,b};bad=(void*)1;if(make(d,&invalid,iid,&bad)!=E_INVALIDARG||bad)return E_FAIL;
        UINT old;memcpy(&old,b,4);UINT unknown=999;memcpy(b,&unknown,4);bad=(void*)1;HRESULT hr=make(d,&desc,iid,&bad);memcpy(b,&old,4);if(hr!=E_NOTIMPL||bad)return E_FAIL;
        size_t dup=n;stream_add(b,&dup,0,&p->pRootSignature,sizeof(p->pRootSignature),8);invalid=(StreamDesc){dup,b};bad=(void*)1;if(make(d,&invalid,iid,&bad)!=E_INVALIDARG||bad)return E_FAIL;
        D3D12_SHADER_BYTECODE cs=p->VS;memcpy(b+n-16,&cs,sizeof(cs));bad=(void*)1;hr=make(d,&desc,iid,&bad);memset(b+n-16,0,16);if(hr!=E_INVALIDARG||bad)return E_FAIL;
        negatives_done=1;puts("V07 STREAM NEGATIVE PASS invalid=6");
    }
    return make(d,&desc,iid,out);
}

int main(void){
    const char *f=getenv("WORMHOLE_NATIVE_TEST_RTV_FORMAT");
    int bgra=f&&strcmp(f,"bgra8")==0,fp16=f&&strcmp(f,"rgba16f")==0;CHECK(!f||bgra||fp16);
    DXGI_FORMAT format=bgra?DXGI_FORMAT_B8G8R8A8_UNORM:fp16?DXGI_FORMAT_R16G16B16A16_FLOAT:DXGI_FORMAT_R8G8B8A8_UNORM;
    static uint8_t rb[128],vs[1048577],ps[1048577];
    size_t nr=read_file("root.guest",rb,sizeof(rb)),nv=read_file("vs.guest",vs,sizeof(vs)),np=read_file("ps.guest",ps,sizeof(ps));
    CHECK(nr==92&&nv&&np);
    HMODULE m=LoadLibraryA("d3d12_xs_native.dll");CHECK(m);
    Factory factory=(Factory)(Slot)GetProcAddress(m,"D3D12XboxCreateDevice");CHECK(factory);
    uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};
    void *d=NULL,*root=NULL,*pso=NULL,*bad=(void *)1;
    CHECK(!factory(NULL,params,&IID_ID3D12Device,&d)&&d);
    CHECK(!AT(d,16,CreateRoot)(d,0,rb,nr,&IID_ID3D12RootSignature,&root)&&root);
    D3D12_GRAPHICS_PIPELINE_STATE_DESC p={0};
    p.pRootSignature=(ID3D12RootSignature *)root;p.VS=(D3D12_SHADER_BYTECODE){vs,nv};p.PS=(D3D12_SHADER_BYTECODE){ps,np};
    p.SampleMask=UINT32_MAX;p.RasterizerState.FillMode=D3D12_FILL_MODE_SOLID;p.RasterizerState.CullMode=D3D12_CULL_MODE_NONE;p.RasterizerState.DepthClipEnable=TRUE;
    p.PrimitiveTopologyType=D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE;p.NumRenderTargets=1;p.RTVFormats[0]=format;p.SampleDesc.Count=1;p.BlendState.RenderTarget[0].RenderTargetWriteMask=15;
    CHECK(nv>=48&&np>=48&&!memcmp(vs,"DXBC",4)&&!memcmp(ps,"DXBC",4));
    /* Valid directory, different digest: exact metadata identity rejects. */
    ps[4]^=1;CHECK(create_via_stream(d,&p,0,NULL,&IID_ID3D12PipelineState,&bad)==E_INVALIDARG&&!bad);ps[4]^=1;
    /* Malformed directory must not reach pipeline creation. */
    uint8_t offset=ps[32];ps[32]=0;bad=(void *)1;
    CHECK(create_via_stream(d,&p,0,NULL,&IID_ID3D12PipelineState,&bad)==E_INVALIDARG&&!bad);ps[32]=offset;
    CHECK(!create_via_stream(d,&p,0,NULL,&IID_ID3D12PipelineState,&pso)&&pso);
    /* Distinct guest handles must retain the shared native pipeline. */
    void *duplicate=NULL;
    CHECK(!create_via_stream(d,&p,0,NULL,&IID_ID3D12PipelineState,&duplicate)&&duplicate&&duplicate!=pso);
    CHECK(AT(pso,2,Release)(pso)==0);
    pso=duplicate;
    const char *life=getenv("WORMHOLE_NATIVE_TEST_PSO_LIFETIME");
    if(life&&strcmp(life,"1")==0){
        /* Same exact shader package, distinct render target format. */
        const DXGI_FORMAT old=p.RTVFormats[0];
        p.RTVFormats[0]=old==DXGI_FORMAT_R8G8B8A8_UNORM?DXGI_FORMAT_B8G8R8A8_UNORM:DXGI_FORMAT_R8G8B8A8_UNORM;
        void *other=NULL;
        CHECK(!create_via_stream(d,&p,0,NULL,&IID_ID3D12PipelineState,&other)&&other&&other!=pso);
        CHECK(AT(other,2,Release)(other)==0);
        /* Last release must retire this format's native pipeline. */
        other=NULL;
        CHECK(!create_via_stream(d,&p,0,NULL,&IID_ID3D12PipelineState,&other)&&other);
        CHECK(AT(other,2,Release)(other)==0);
        p.RTVFormats[0]=old;
        puts("V06I XBOX PSO FORMAT LIFETIME PASS");
    }
    D3D12_HEAP_PROPERTIES heap={0};heap.Type=D3D12_HEAP_TYPE_DEFAULT;heap.CreationNodeMask=heap.VisibleNodeMask=1;
    D3D12_RESOURCE_DESC im={0};im.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D;im.Width=im.Height=8;im.DepthOrArraySize=im.MipLevels=1;im.Format=format;im.SampleDesc.Count=1;im.Flags=D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    void *image=NULL,*buffer=NULL,*dh=NULL,*q=NULL,*a=NULL,*l=NULL;
    CHECK(!AT(d,27,CreateRes)(d,&heap,0,&im,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,&image));
    heap.Type=D3D12_HEAP_TYPE_READBACK;D3D12_RESOURCE_DESC b={0};b.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER;b.Width=2048;b.Height=1;b.DepthOrArraySize=b.MipLevels=1;b.SampleDesc.Count=1;b.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    CHECK(!AT(d,27,CreateRes)(d,&heap,0,&b,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&buffer));
    D3D12_DESCRIPTOR_HEAP_DESC hd={0};hd.Type=D3D12_DESCRIPTOR_HEAP_TYPE_RTV;hd.NumDescriptors=1;
    CHECK(!AT(d,14,CreateHeap)(d,&hd,&IID_ID3D12DescriptorHeap,&dh));
    D3D12_CPU_DESCRIPTOR_HANDLE h={AT(dh,9,CpuHandle)(dh)};AT(d,20,CreateRtv)(d,image,NULL,h);
    D3D12_COMMAND_QUEUE_DESC qd={0};uint32_t ld[4]={0,0,1,0};
    CHECK(!AT(d,8,CreateQueue)(d,&qd,&IID_ID3D12CommandQueue,&q));
    CHECK(!AT(d,9,CreateAlloc)(d,0,&IID_ID3D12CommandAllocator,&a));
    CHECK(!AT(d,73,CreateList)(d,ld,a,NULL,&IID_ID3D12GraphicsCommandList,&l));
    float black[4]={0,0,0,1},red[4]={1,0,0,1},blue[4]={0,0,1,1};
    AT(l,52,ClearRtv)(l,h,black,0,NULL);record_draw(l,root,pso,h,(RECT){0,0,4,8},red);
    CHECK(!AT(l,9,NoArg)(l));void *lists[]={l};AT(q,10,Execute)(q,1,lists);
    CHECK(!AT(a,8,NoArg)(a)&&!AT(l,10,ResetList)(l,a,NULL));
    record_draw(l,root,pso,h,(RECT){4,0,8,8},blue);
    AT(root,2,Release)(root);AT(pso,2,Release)(pso);AT(dh,2,Release)(dh);
    D3D12_RESOURCE_BARRIER barrier={0};barrier.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;barrier.Transition.pResource=(ID3D12Resource *)image;barrier.Transition.Subresource=D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;barrier.Transition.StateBefore=D3D12_RESOURCE_STATE_RENDER_TARGET;barrier.Transition.StateAfter=D3D12_RESOURCE_STATE_COPY_SOURCE;
    AT(l,26,Barrier)(l,1,&barrier);
    D3D12_TEXTURE_COPY_LOCATION src={0},dst={0};src.pResource=(ID3D12Resource *)image;src.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;dst.pResource=(ID3D12Resource *)buffer;dst.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT;dst.PlacedFootprint.Footprint=(D3D12_SUBRESOURCE_FOOTPRINT){format,8,8,1,256};
    AT(l,16,TextureCopy)(l,&dst,0,0,0,&src,NULL);CHECK(!AT(l,9,NoArg)(l));AT(q,10,Execute)(q,1,lists);
    D3D12_RANGE full={0,2048},empty={0,0};uint8_t *mapped=NULL;CHECK(!AT(buffer,8,Map)(buffer,0,&full,(void **)&mapped)&&mapped);
    const uint8_t r[]={255,0,0,255},bl[]={0,0,255,255};
    const uint8_t hr[]={0,0x3c,0,0,0,0,0,0x3c},hb[]={0,0,0,0,0,0x3c,0,0x3c};
    unsigned bytes=fp16?8:4;
    for(unsigned y=0;y<8;y++){
        for(unsigned x=0;x<8;x++){const uint8_t *want=fp16?(x<4?hr:hb):((x<4)^bgra?r:bl);CHECK(!memcmp(mapped+y*256+x*bytes,want,bytes));}
        for(unsigned x=8*bytes;x<256;x++)CHECK(!mapped[y*256+x]);
    }
    AT(buffer,9,Unmap)(buffer,0,&empty);AT(l,2,Release)(l);AT(a,2,Release)(a);AT(q,2,Release)(q);AT(image,2,Release)(image);AT(buffer,2,Release)(buffer);CHECK(AT(d,2,Release)(d)==0);FreeLibrary(m);
    if(f)printf("V06 RTV FORMAT PASS format=%s pixels=64\n",f);
    puts("V06I XBOX PSO REUSE PASS distinct_handles=1 original_released=1");
    puts("V07 STREAM RASTER PASS draws=2 pixels=64 unknown_shader_rejected=1");return 0;
}
