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
    D3D12_VIEWPORT vp={0,0,640,360,0,1};
    AT(l,25,Bind)(l,pso);AT(l,34,Bind)(l,root);AT(l,20,Topology)(l,4);
    AT(l,21,Viewport)(l,1,&vp);AT(l,22,Scissors)(l,1,&clip);AT(l,50,Targets)(l,1,&h,FALSE,NULL);
    AT(l,40,Constants)(l,0,2,c,0);AT(l,40,Constants)(l,0,2,c+2,2);
    AT(l,12,Draw)(l,3,1,0,0);
}
typedef struct { uint64_t token; uint32_t resource_count,padding; void *const *resources; } PresentPlane;
typedef HRESULT (WINAPI *Present)(void *,UINT,const PresentPlane *,const void *);

int main(void){
    static uint8_t rb[128],vs[1048577],ps[1048577];
    size_t nr=read_file("root.guest",rb,sizeof(rb)),nv=read_file("vs.guest",vs,sizeof(vs)),np=read_file("ps.guest",ps,sizeof(ps));
    CHECK(nr==92&&nv&&np);
    HMODULE m=LoadLibraryA("d3d12_xs_native.dll");CHECK(m);
    Factory factory=(Factory)(Slot)GetProcAddress(m,"D3D12XboxCreateDevice");CHECK(factory);
    uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};
    void *d=NULL,*root=NULL,*pso=NULL;
    CHECK(!factory(NULL,params,&IID_ID3D12Device,&d)&&d);
    CHECK(!AT(d,16,CreateRoot)(d,0,rb,nr,&IID_ID3D12RootSignature,&root)&&root);
    D3D12_GRAPHICS_PIPELINE_STATE_DESC p={0};
    p.pRootSignature=(ID3D12RootSignature *)root;p.VS=(D3D12_SHADER_BYTECODE){vs,nv};p.PS=(D3D12_SHADER_BYTECODE){ps,np};
    p.SampleMask=UINT32_MAX;p.RasterizerState.FillMode=D3D12_FILL_MODE_SOLID;p.RasterizerState.CullMode=D3D12_CULL_MODE_NONE;p.RasterizerState.DepthClipEnable=TRUE;
    p.PrimitiveTopologyType=D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE;p.NumRenderTargets=1;p.RTVFormats[0]=DXGI_FORMAT_R8G8B8A8_UNORM;p.SampleDesc.Count=1;p.BlendState.RenderTarget[0].RenderTargetWriteMask=15;
    CHECK(!AT(d,60,CreatePso)(d,&p,0,NULL,&IID_ID3D12PipelineState,&pso)&&pso);
    D3D12_HEAP_PROPERTIES heap={0};heap.Type=D3D12_HEAP_TYPE_DEFAULT;heap.CreationNodeMask=heap.VisibleNodeMask=1;
    D3D12_RESOURCE_DESC im={0};im.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D;im.Width=640;im.Height=360;im.DepthOrArraySize=im.MipLevels=1;im.Format=DXGI_FORMAT_R8G8B8A8_UNORM;im.SampleDesc.Count=1;im.Flags=D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    void *image=NULL,*dh=NULL,*q=NULL,*a=NULL,*l=NULL;
    CHECK(!AT(d,27,CreateRes)(d,&heap,0,&im,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,&image));
    D3D12_DESCRIPTOR_HEAP_DESC hd={0};hd.Type=D3D12_DESCRIPTOR_HEAP_TYPE_RTV;hd.NumDescriptors=1;
    CHECK(!AT(d,14,CreateHeap)(d,&hd,&IID_ID3D12DescriptorHeap,&dh));
    D3D12_CPU_DESCRIPTOR_HANDLE h={AT(dh,9,CpuHandle)(dh)};AT(d,20,CreateRtv)(d,image,NULL,h);
    D3D12_COMMAND_QUEUE_DESC qd={0};uint32_t ld[4]={0,0,1,0};
    CHECK(!AT(d,8,CreateQueue)(d,&qd,&IID_ID3D12CommandQueue,&q));
    CHECK(!AT(d,9,CreateAlloc)(d,0,&IID_ID3D12CommandAllocator,&a));
    CHECK(!AT(d,73,CreateList)(d,ld,a,NULL,&IID_ID3D12GraphicsCommandList,&l));
    D3D12_RESOURCE_BARRIER b={0};b.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;b.Transition.pResource=(ID3D12Resource *)image;b.Transition.Subresource=D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;b.Transition.StateBefore=D3D12_RESOURCE_STATE_RENDER_TARGET;b.Transition.StateAfter=D3D12_RESOURCE_STATE_COPY_SOURCE;
    const float background[4]={0.02f,0.04f,0.08f,1},cyan[4]={0,1,1,1},white[4]={1,1,1,1},blue[4]={0,0,1,1};
    void *resources[]={image};PresentPlane plane={11,1,0,resources};
    for(unsigned i=0;i<180;i++){
        if(i){
            CHECK(!AT(a,8,NoArg)(a)&&!AT(l,10,ResetList)(l,a,NULL));
            D3D12_RESOURCE_BARRIER reverse=b;reverse.Transition.StateBefore=b.Transition.StateAfter;reverse.Transition.StateAfter=b.Transition.StateBefore;AT(l,26,Barrier)(l,1,&reverse);
        }
        AT(l,52,ClearRtv)(l,h,background,0,NULL);
        record_draw(l,root,pso,h,(RECT){32,32,608,48},cyan);
        record_draw(l,root,pso,h,(RECT){32,312,608,328},blue);
        LONG x=32+(LONG)((i<90?i:179-i)*5);
        record_draw(l,root,pso,h,(RECT){x,100,x+96,260},white);
        AT(l,26,Barrier)(l,1,&b);
        CHECK(!AT(l,9,NoArg)(l));void *lists[]={l};AT(q,10,Execute)(q,1,lists);
        plane.token=11+i;CHECK(!AT(q,30,Present)(q,1,&plane,NULL));
        Sleep(50);
    }
    AT(l,2,Release)(l);AT(a,2,Release)(a);AT(q,2,Release)(q);AT(dh,2,Release)(dh);AT(image,2,Release)(image);AT(pso,2,Release)(pso);AT(root,2,Release)(root);CHECK(AT(d,2,Release)(d)==0);FreeLibrary(m);
    puts("WORMHOLE VISIBLE DEMO PASS frames=180 draws=540 extent=640x360");
    return 0;
}
