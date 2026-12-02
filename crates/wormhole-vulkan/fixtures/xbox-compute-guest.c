/* SPDX-License-Identifier: GPL-3.0-only */
#include <windows.h>
#include <initguid.h>
#include <d3d12.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>
typedef void (WINAPI *Slot)(void);
#define AT(o,n,T) ((T)((*(Slot **)(o))[n]))
typedef HRESULT (WINAPI *Factory)(void *,const void *,const GUID *,void **);
typedef HRESULT (WINAPI *Query)(void *,const GUID *,void **);
typedef ULONG (WINAPI *Release)(void *);
typedef D3D12_RESOURCE_ALLOCATION_INFO *(WINAPI *AllocationInfo)(D3D12_RESOURCE_ALLOCATION_INFO *,void *,UINT,UINT,const D3D12_RESOURCE_DESC *);
typedef HRESULT (WINAPI *CreateMemoryHeap)(void *,const D3D12_HEAP_DESC *,const GUID *,void **);
typedef HRESULT (WINAPI *CreatePlaced)(void *,void *,uint64_t,const D3D12_RESOURCE_DESC *,D3D12_RESOURCE_STATES,const D3D12_CLEAR_VALUE *,const GUID *,void **);
typedef D3D12_HEAP_DESC *(WINAPI *HeapDesc)(void *,D3D12_HEAP_DESC *);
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

typedef HRESULT (WINAPI *CreateRoot)(void *,UINT,const void *,SIZE_T,const GUID *,void **);
typedef HRESULT (WINAPI *CreatePso)(void *,const D3D12_COMPUTE_PIPELINE_STATE_DESC *,UINT,const void *,const GUID *,void **);
typedef void (WINAPI *Bind)(void *,void *);
typedef void (WINAPI *BindUav)(void *,UINT,uint64_t);
typedef void (WINAPI *Constants)(void *,UINT,UINT,const void *,UINT);
typedef struct { const void *data; uint64_t bytes; } NativePart;
typedef struct { void *root; NativePart parts[4]; } NativeComputeDesc;
typedef HRESULT (WINAPI *DeserializeCompute)(void *,const NativeComputeDesc *,const GUID *,void **);
typedef void (WINAPI *Dispatch)(void *,UINT,UINT,UINT);
typedef uint64_t (WINAPI *Address)(void *);
#define CHECK(x) do{if(!(x)){fprintf(stderr,"failed at line %d\n",__LINE__);return 1;}}while(0)
static size_t read_file(const char *name,uint8_t *b,size_t max){FILE *f=fopen(name,"rb");if(!f)return 0;size_t n=fread(b,1,max,f);int ok=feof(f)&&!ferror(f);fclose(f);return ok?n:0;}
typedef uint64_t (WINAPI *GpuHandle)(void *);
typedef UINT (WINAPI *Increment)(void *,D3D12_DESCRIPTOR_HEAP_TYPE);
typedef void (WINAPI *CreateUav)(void *,void *,void *,const D3D12_UNORDERED_ACCESS_VIEW_DESC *,D3D12_CPU_DESCRIPTOR_HANDLE);
typedef void (WINAPI *CopySimple)(void *,UINT,D3D12_CPU_DESCRIPTOR_HANDLE,D3D12_CPU_DESCRIPTOR_HANDLE,D3D12_DESCRIPTOR_HEAP_TYPE);
typedef void (WINAPI *BindHeaps)(void *,UINT,void *const *);
typedef void (WINAPI *BindTable)(void *,UINT,D3D12_GPU_DESCRIPTOR_HANDLE);
typedef HRESULT (WINAPI *GraphicsPso)(void *,const D3D12_GRAPHICS_PIPELINE_STATE_DESC *,UINT,const void *,const GUID *,void **);
typedef void (WINAPI *Topology)(void *,UINT);
typedef void (WINAPI *Viewport)(void *,UINT,const D3D12_VIEWPORT *);
typedef void (WINAPI *Scissors)(void *,UINT,const RECT *);
typedef void (WINAPI *Targets)(void *,UINT,const D3D12_CPU_DESCRIPTOR_HANDLE *,BOOL,const D3D12_CPU_DESCRIPTOR_HANDLE *);
typedef void (WINAPI *Draw)(void *,UINT,UINT,UINT,UINT);
typedef struct { uint64_t token; uint32_t resource_count,padding; void *const *resources; } PresentPlane;
typedef HRESULT (WINAPI *Present)(void *,UINT,const PresentPlane *,const void *);
typedef struct {void *root,*pso,*image,*readback,*rtv;D3D12_CPU_DESCRIPTOR_HANDLE handle;} MvpGraphics;
static int mvp_graphics_create(void *d,MvpGraphics *g){
    static uint8_t root[128],vs[1048577],ps[1048577];
    size_t nr=read_file("graphics-root.guest",root,sizeof(root)),nv=read_file("vs.guest",vs,sizeof(vs)),np=read_file("ps.guest",ps,sizeof(ps));
    CHECK(nr==92&&nv&&np);
    CHECK(!AT(d,16,CreateRoot)(d,0,root,nr,&IID_ID3D12RootSignature,&g->root));
    D3D12_GRAPHICS_PIPELINE_STATE_DESC p={0};
    p.pRootSignature=(ID3D12RootSignature *)g->root;p.VS=(D3D12_SHADER_BYTECODE){vs,nv};p.PS=(D3D12_SHADER_BYTECODE){ps,np};
    p.SampleMask=UINT32_MAX;p.RasterizerState.FillMode=D3D12_FILL_MODE_SOLID;p.RasterizerState.CullMode=D3D12_CULL_MODE_NONE;p.RasterizerState.DepthClipEnable=TRUE;
    p.PrimitiveTopologyType=D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE;p.NumRenderTargets=1;p.RTVFormats[0]=DXGI_FORMAT_R8G8B8A8_UNORM;p.SampleDesc.Count=1;p.BlendState.RenderTarget[0].RenderTargetWriteMask=15;
    CHECK(!AT(d,60,GraphicsPso)(d,&p,0,NULL,&IID_ID3D12PipelineState,&g->pso));
    D3D12_HEAP_PROPERTIES heap={0};heap.Type=D3D12_HEAP_TYPE_DEFAULT;heap.CreationNodeMask=heap.VisibleNodeMask=1;
    D3D12_RESOURCE_DESC im={0};im.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D;im.Width=im.Height=8;im.DepthOrArraySize=im.MipLevels=1;im.Format=DXGI_FORMAT_R8G8B8A8_UNORM;im.SampleDesc.Count=1;im.Flags=D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    D3D12_RESOURCE_ALLOCATION_INFO ai={0};
    CHECK(AT(d,25,AllocationInfo)(&ai,d,0,1,&im)==&ai&&ai.SizeInBytes&&ai.SizeInBytes!=UINT64_MAX&&ai.Alignment==65536);
    D3D12_HEAP_DESC memory_desc={0};memory_desc.SizeInBytes=ai.SizeInBytes;memory_desc.Properties=heap;memory_desc.Flags=D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES;
    void *memory=NULL;CHECK(!AT(d,28,CreateMemoryHeap)(d,&memory_desc,&IID_ID3D12Heap,&memory));
    CHECK(!AT(d,29,CreatePlaced)(d,memory,0,&im,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,&g->image));
    CHECK(AT(memory,2,Release)(memory)==0); // native image retains backing after heap close
    heap.Type=D3D12_HEAP_TYPE_READBACK;D3D12_RESOURCE_DESC b={0};b.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER;b.Width=2048;b.Height=1;b.DepthOrArraySize=b.MipLevels=1;b.SampleDesc.Count=1;b.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    CHECK(!AT(d,27,CreateRes)(d,&heap,0,&b,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&g->readback));
    D3D12_DESCRIPTOR_HEAP_DESC hd={0};hd.Type=D3D12_DESCRIPTOR_HEAP_TYPE_RTV;hd.NumDescriptors=1;
    CHECK(!AT(d,14,CreateHeap)(d,&hd,&IID_ID3D12DescriptorHeap,&g->rtv));
    g->handle.ptr=AT(g->rtv,9,CpuHandle)(g->rtv);AT(d,20,CreateRtv)(d,g->image,NULL,g->handle);return 0;
}
static void mvp_draw(void *l,MvpGraphics *g,int blue){
    const FLOAT black[4]={0,0,0,1},red[4]={1,0,0,1},b[4]={0,0,1,1};
    D3D12_VIEWPORT vp={0,0,8,8,0,1};RECT clip=blue?(RECT){4,0,8,8}:(RECT){0,0,4,8};
    if(!blue)AT(l,52,ClearRtv)(l,g->handle,black,0,NULL);
    AT(l,25,Bind)(l,g->pso);AT(l,34,Bind)(l,g->root);AT(l,20,Topology)(l,4);
    AT(l,21,Viewport)(l,1,&vp);AT(l,22,Scissors)(l,1,&clip);AT(l,50,Targets)(l,1,&g->handle,FALSE,NULL);
    AT(l,40,Constants)(l,0,4,blue?b:red,0);AT(l,12,Draw)(l,3,1,0,0);
}
static void mvp_readback(void *l,MvpGraphics *g){
    D3D12_RESOURCE_BARRIER b={0};b.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;b.Transition.pResource=(ID3D12Resource *)g->image;b.Transition.Subresource=D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;b.Transition.StateBefore=D3D12_RESOURCE_STATE_RENDER_TARGET;b.Transition.StateAfter=D3D12_RESOURCE_STATE_COPY_SOURCE;
    AT(l,26,Barrier)(l,1,&b);
    D3D12_TEXTURE_COPY_LOCATION src={0},dst={0};src.pResource=(ID3D12Resource *)g->image;src.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;dst.pResource=(ID3D12Resource *)g->readback;dst.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT;dst.PlacedFootprint.Footprint=(D3D12_SUBRESOURCE_FOOTPRINT){DXGI_FORMAT_R8G8B8A8_UNORM,8,8,1,256};
    AT(l,16,TextureCopy)(l,&dst,0,0,0,&src,NULL);
}
static int mvp_verify_present(void *q,MvpGraphics *g){
    D3D12_RANGE full={0,2048},empty={0,0};uint8_t *mapped=NULL;
    CHECK(!AT(g->readback,8,Map)(g->readback,0,&full,(void **)&mapped)&&mapped);
    const uint8_t red[]={255,0,0,255},blue[]={0,0,255,255};
    for(unsigned y=0;y<8;y++){
        for(unsigned x=0;x<8;x++)CHECK(!memcmp(mapped+y*256+x*4,x<4?red:blue,4));
        for(unsigned x=32;x<256;x++)CHECK(mapped[y*256+x]==0);
    }
    AT(g->readback,9,Unmap)(g->readback,0,&empty);
    void *resources[]={g->image};PresentPlane plane={11,1,0,resources};
    CHECK(!AT(q,30,Present)(q,1,&plane,NULL));
    AT(g->root,2,Release)(g->root);AT(g->pso,2,Release)(g->pso);AT(g->rtv,2,Release)(g->rtv);
    AT(g->image,2,Release)(g->image);AT(g->readback,2,Release)(g->readback);
    return 0;
}
/* Synthetic-only cross-queue dataflow: compute result -> XMem scattered
 * backing -> aliased source -> native readback, with the same device.
 * No writable shader VA into XMem, no mixed-list XMem submission. */
typedef HRESULT (WINAPI *Register)(void *,uint64_t,UINT,SIZE_T *);
typedef void (WINAPI *Unregister)(void *,SIZE_T);
typedef HRESULT (WINAPI *VirtualPlace)(void *,uint64_t,const D3D12_RESOURCE_DESC *,D3D12_RESOURCE_STATES,const D3D12_CLEAR_VALUE *,const GUID *,void **);
typedef void (WINAPI *FixtureConfigure)(unsigned);
typedef void *(WINAPI *FixturePages)(void);
typedef unsigned (WINAPI *FixtureCounter)(void);
typedef void (WINAPI *FixtureFree)(void);
static int mvp_xmem_publish(void *d,void *computed,void *readback){
    HMODULE xm=LoadLibraryW(L"xmem.dll");CHECK(xm);
    FixtureConfigure configure=(FixtureConfigure)(Slot)GetProcAddress(xm,"fixture_configure");
    FixturePages pages=(FixturePages)(Slot)GetProcAddress(xm,"fixture_pages");
    FixtureFree free_pages=(FixtureFree)(Slot)GetProcAddress(xm,"fixture_free_pages");
    FixtureCounter acquired=(FixtureCounter)(Slot)GetProcAddress(xm,"fixture_acquired"),released=(FixtureCounter)(Slot)GetProcAddress(xm,"fixture_released");
    FixtureCounter notes=(FixtureCounter)(Slot)GetProcAddress(xm,"fixture_notes"),bytes=(FixtureCounter)(Slot)GetProcAddress(xm,"fixture_note_bytes"),invalid=(FixtureCounter)(Slot)GetProcAddress(xm,"fixture_note_invalid");
    CHECK(configure&&pages&&free_pages&&acquired&&released&&notes&&bytes&&invalid);
    uint8_t *mem=pages();CHECK(mem);configure(7);
    mem[65536-33]=0x9b;mem[2*65536+32]=0x6c;
    SIZE_T pool=0;CHECK(!AT(d,74,Register)(d,0x10000,2,&pool)&&pool);
    D3D12_RESOURCE_DESC desc={0};desc.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER;desc.Width=64;desc.Height=1;desc.DepthOrArraySize=desc.MipLevels=1;desc.SampleDesc.Count=1;desc.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    void *w=NULL,*r=NULL,*q=NULL,*a=NULL,*l=NULL;
    CHECK(!AT(d,44,VirtualPlace)(d,0x1ffe0,&desc,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&w));
    CHECK(!AT(d,44,VirtualPlace)(d,0x1ffe0,&desc,D3D12_RESOURCE_STATE_GENERIC_READ,NULL,&IID_ID3D12Resource,&r));
    D3D12_COMMAND_QUEUE_DESC qd={0};qd.Type=D3D12_COMMAND_LIST_TYPE_COPY;uint32_t ld[4]={D3D12_COMMAND_LIST_TYPE_COPY,0,1,0};
    CHECK(!AT(d,8,CreateQueue)(d,&qd,&IID_ID3D12CommandQueue,&q)&&!AT(d,9,CreateAlloc)(d,qd.Type,&IID_ID3D12CommandAllocator,&a)&&!AT(d,73,CreateList)(d,ld,a,NULL,&IID_ID3D12GraphicsCommandList,&l));
    AT(l,15,Copy)(l,w,0,computed,0,64);
    AT(l,15,Copy)(l,readback,0,r,0,64);
    CHECK(!AT(l,9,NoArg)(l));void *lists[]={l};AT(q,10,Execute)(q,1,lists);
    D3D12_RANGE full={0,64},empty={0,0};uint32_t *mapped=NULL;
    CHECK(!AT(readback,8,Map)(readback,0,&full,(void **)&mapped)&&mapped);
    for(unsigned i=0;i<16;i++){
        uint32_t v;memcpy(&v,mem+(i<8?65536-32+i*4:2*65536+(i-8)*4),4);
        CHECK(v==17&&mapped[i]==17);
    }
    AT(readback,9,Unmap)(readback,0,&empty);
    CHECK(mem[65536-33]==0x9b&&mem[2*65536+32]==0x6c);
    CHECK(notes()==2&&bytes()==64&&!invalid()&&acquired()==released());
    AT(l,2,Release)(l);AT(a,2,Release)(a);AT(q,2,Release)(q);
    AT(w,2,Release)(w);AT(r,2,Release)(r);AT(d,75,Unregister)(d,pool);
    CHECK(acquired()==released());free_pages();FreeLibrary(xm);
    puts("MVP XMEM DATAFLOW PASS compute_words=16 cross_page_bytes=64 writes=2 guards=2 leases_balanced=1");
    return 0;
}
static int table_compute(void){
    int mvp=getenv("WORMHOLE_NATIVE_MVP")!=NULL;int xmem=getenv("WORMHOLE_NATIVE_MVP_XMEM")!=NULL;MvpGraphics graphics={0};
    int ring=getenv("WORMHOLE_NATIVE_TEST_ASYNC_TABLE_RING")!=NULL;
    CHECK((!xmem||mvp)&&(!ring||!mvp));
    static uint8_t rb[4096],cs[1048577];size_t nr=read_file("root.guest",rb,sizeof(rb)),nc=read_file("cs.guest",cs,sizeof(cs));CHECK(nr&&nc);
    HMODULE m=LoadLibraryA("d3d12_xs_native.dll");CHECK(m);
    Factory factory=(Factory)(Slot)GetProcAddress(m,"D3D12XboxCreateDevice");CHECK(factory);
    uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};void *d=NULL,*root=NULL,*pso=NULL;
    CHECK(!factory(NULL,params,&IID_ID3D12Device,&d));
    if(mvp)CHECK(!mvp_graphics_create(d,&graphics));
    CHECK(!AT(d,16,CreateRoot)(d,0,rb,nr,&IID_ID3D12RootSignature,&root));
    D3D12_COMPUTE_PIPELINE_STATE_DESC p={0};p.pRootSignature=(ID3D12RootSignature *)root;p.CS=(D3D12_SHADER_BYTECODE){cs,nc};
    CHECK(!AT(d,62,CreatePso)(d,&p,0,NULL,&IID_ID3D12PipelineState,&pso));
    D3D12_RESOURCE_DESC desc={0};desc.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER;desc.Width=512;desc.Height=1;desc.DepthOrArraySize=desc.MipLevels=1;desc.SampleDesc.Count=1;desc.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR;desc.Flags=D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    D3D12_HEAP_PROPERTIES heap={0};heap.Type=D3D12_HEAP_TYPE_DEFAULT;heap.CreationNodeMask=heap.VisibleNodeMask=1;
    void *x=NULL,*readback=NULL,*q=NULL,*a=NULL,*l=NULL,*cpu=NULL,*gpu=NULL;
    if(mvp){
        D3D12_HEAP_DESC h={0};h.SizeInBytes=2*65536;h.Properties=heap;h.Flags=D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS;
        void *memory=NULL;CHECK(!AT(d,28,CreateMemoryHeap)(d,&h,&IID_ID3D12Heap,&memory));
        CHECK(!AT(d,29,CreatePlaced)(d,memory,65536,&desc,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&x));
        CHECK(AT(memory,2,Release)(memory)==0);
    }else CHECK(!AT(d,27,CreateRes)(d,&heap,0,&desc,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&x));
    heap.Type=D3D12_HEAP_TYPE_READBACK;desc.Flags=0;if(ring)desc.Width=7*256;
    CHECK(!AT(d,27,CreateRes)(d,&heap,0,&desc,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&readback));
    D3D12_DESCRIPTOR_HEAP_DESC hd={0};hd.Type=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;hd.NumDescriptors=2;
    CHECK(!AT(d,14,CreateHeap)(d,&hd,&IID_ID3D12DescriptorHeap,&cpu));hd.Flags=D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE;
    CHECK(!AT(d,14,CreateHeap)(d,&hd,&IID_ID3D12DescriptorHeap,&gpu));
    UINT stride=AT(d,15,Increment)(d,hd.Type);D3D12_CPU_DESCRIPTOR_HANDLE src={AT(cpu,9,CpuHandle)(cpu)},dst={AT(gpu,9,CpuHandle)(gpu)+stride};
    D3D12_GPU_DESCRIPTOR_HANDLE table={AT(gpu,10,GpuHandle)(gpu)+stride};
    D3D12_UNORDERED_ACCESS_VIEW_DESC view={0};view.Format=DXGI_FORMAT_R32_TYPELESS;view.ViewDimension=D3D12_UAV_DIMENSION_BUFFER;view.Buffer.NumElements=64;view.Buffer.Flags=D3D12_BUFFER_UAV_FLAG_RAW;
    AT(d,19,CreateUav)(d,x,NULL,&view,src);AT(d,24,CopySimple)(d,1,dst,src,hd.Type);
    D3D12_COMMAND_QUEUE_DESC qd={0};qd.Type=mvp?D3D12_COMMAND_LIST_TYPE_DIRECT:D3D12_COMMAND_LIST_TYPE_COMPUTE;uint32_t ld[4]={(uint32_t)qd.Type,0,1,0};
    CHECK(!AT(d,8,CreateQueue)(d,&qd,&IID_ID3D12CommandQueue,&q)&&!AT(d,9,CreateAlloc)(d,qd.Type,&IID_ID3D12CommandAllocator,&a)&&!AT(d,73,CreateList)(d,ld,a,NULL,&IID_ID3D12GraphicsCommandList,&l));
    AT(l,25,Bind)(l,pso);AT(l,33,Bind)(l,root);void *heaps[]={gpu};AT(l,32,BindHeaps)(l,1,heaps);
    uint32_t v=17;AT(l,39,Constants)(l,1,1,&v,0);AT(l,14,Dispatch)(l,1,1,1);CHECK(AT(l,9,NoArg)(l)==E_INVALIDARG);
    if(ring){
        void *allocs[7]={a},*lists[7]={l},*fence=NULL;
        CHECK(!AT(d,36,CreateFence)(d,0,D3D12_FENCE_FLAG_SHARED,&IID_ID3D12Fence,&fence));
        CHECK(!AT(a,8,NoArg)(a)&&!AT(l,10,ResetList)(l,a,NULL));
        /* Pre-record all lists so allocation RPCs do not drain the ring.
           Alternate two target offsets and mutate the source descriptor
           after each recording. Every list owns a separate snapshot. */
        for(unsigned i=0;i<7;i++){
            if(i)CHECK(!AT(d,9,CreateAlloc)(d,qd.Type,&IID_ID3D12CommandAllocator,&allocs[i])&&
                !AT(d,73,CreateList)(d,ld,allocs[i],NULL,&IID_ID3D12GraphicsCommandList,&lists[i]));
            void *item=lists[i];
            view.Buffer.FirstElement=(i&1)*64;
            AT(d,19,CreateUav)(d,x,NULL,&view,src);AT(d,24,CopySimple)(d,1,dst,src,hd.Type);
            AT(item,25,Bind)(item,pso);AT(item,33,Bind)(item,root);
            AT(item,32,BindHeaps)(item,1,heaps);AT(item,35,BindTable)(item,0,table);
            v=17+i*11;AT(item,39,Constants)(item,1,1,&v,0);AT(item,14,Dispatch)(item,1,1,1);
            AT(item,15,Copy)(item,readback,i*256,x,(i&1)*256,256);
            CHECK(!AT(item,9,NoArg)(item));
        }
        AT(cpu,2,Release)(cpu);AT(gpu,2,Release)(gpu);
        for(unsigned i=0;i<7;i++){
            AT(q,10,Execute)(q,1,&lists[i]);
            CHECK(!AT(q,14,QueueFence)(q,fence,i+1));
        }
        CHECK(!AT(fence,9,Event)(fence,7,NULL));
        CHECK(AT(fence,8,Completed)(fence)==7);
        D3D12_RANGE full={0,7*256},empty={0,0};uint32_t *mapped=NULL;
        CHECK(!AT(readback,8,Map)(readback,0,&full,(void **)&mapped)&&mapped);
        for(unsigned i=0;i<7;i++)for(unsigned j=0;j<64;j++)CHECK(mapped[i*64+j]==17+i*11);
        AT(readback,9,Unmap)(readback,0,&empty);
        for(unsigned i=0;i<7;i++){AT(lists[i],2,Release)(lists[i]);AT(allocs[i],2,Release)(allocs[i]);}
        AT(fence,2,Release)(fence);AT(root,2,Release)(root);AT(pso,2,Release)(pso);
        AT(q,2,Release)(q);AT(x,2,Release)(x);AT(readback,2,Release)(readback);
        CHECK(AT(d,2,Release)(d)==0);FreeLibrary(m);
        puts("V07 ASYNC TABLE PASS batches=7 words=448 snapshots=7 fence=7");
        return 0;
    }
    CHECK(!AT(a,8,NoArg)(a)&&!AT(l,10,ResetList)(l,a,NULL));
    AT(l,25,Bind)(l,pso);AT(l,33,Bind)(l,root);AT(l,32,BindHeaps)(l,1,heaps);AT(l,35,BindTable)(l,0,table);
    AT(l,39,Constants)(l,1,1,&v,0);AT(l,14,Dispatch)(l,1,1,1);
    if(mvp){mvp_draw(l,&graphics,0);AT(l,25,Bind)(l,pso);}
    view.Buffer.FirstElement=64;AT(d,19,CreateUav)(d,x,NULL,&view,src);AT(d,24,CopySimple)(d,1,dst,src,hd.Type);
    v=57;AT(l,39,Constants)(l,1,1,&v,0);AT(l,14,Dispatch)(l,1,1,1);
    if(mvp){mvp_draw(l,&graphics,1);mvp_readback(l,&graphics);}
    AT(l,15,Copy)(l,readback,0,x,0,512);CHECK(!AT(l,9,NoArg)(l));
    AT(cpu,2,Release)(cpu);AT(gpu,2,Release)(gpu);AT(root,2,Release)(root);AT(pso,2,Release)(pso);if(!xmem)AT(x,2,Release)(x);
    void *lists[]={l};AT(q,10,Execute)(q,1,lists);
    D3D12_RANGE full={0,512},empty={0,0};uint32_t *mapped=NULL;CHECK(!AT(readback,8,Map)(readback,0,&full,(void **)&mapped));
    for(unsigned i=0;i<128;i++)CHECK(mapped[i]==(i<64?17u:57u));
    AT(readback,9,Unmap)(readback,0,&empty);if(mvp)CHECK(!mvp_verify_present(q,&graphics));if(xmem){CHECK(!mvp_xmem_publish(d,x,readback));AT(x,2,Release)(x);}AT(l,2,Release)(l);AT(a,2,Release)(a);AT(q,2,Release)(q);AT(readback,2,Release)(readback);
    CHECK(AT(d,2,Release)(d)==0);FreeLibrary(m);puts("V06 RAW TABLE PASS dispatches=2 words=128 snapshots=2 missing_rejected=1");
    if(mvp)puts("MVP CONSOLIDATED PASS devices=1 lists=1 dispatches=2 draws=2 words=128 pixels=64 presents=1");
    return 0;
}
static int inline_compute(void){
    int ring=getenv("WORMHOLE_NATIVE_TEST_ASYNC_INLINE_RING")!=NULL;
    static uint8_t rb[4096],cs[1048577];size_t nr=read_file("root.guest",rb,sizeof(rb)),nc=read_file("cs.guest",cs,sizeof(cs));CHECK(nr&&nc);
    HMODULE m=LoadLibraryA("d3d12_xs_native.dll");CHECK(m);
    Factory factory=(Factory)(Slot)GetProcAddress(m,"D3D12XboxCreateDevice");CHECK(factory);
    uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};void *d=NULL,*root=NULL,*pso=NULL;
    CHECK(!factory(NULL,params,&IID_ID3D12Device,&d));
    CHECK(!AT(d,16,CreateRoot)(d,0,rb,nr,&IID_ID3D12RootSignature,&root));
    D3D12_COMPUTE_PIPELINE_STATE_DESC p={0};p.pRootSignature=(ID3D12RootSignature *)root;p.CS=(D3D12_SHADER_BYTECODE){cs,nc};
    int slot67=getenv("WORMHOLE_NATIVE_TEST_SLOT67")!=NULL;
    if(slot67){
        static uint8_t code[1048577];size_t n=read_file("new.bin",code,sizeof(code));CHECK(n&&n%4==0);
        uint32_t state[7]={0,0,0,0x00010040,1,0x402c0000,20},unknown[5]={1,2,3,4,5};
        NativeComputeDesc native={root,{{state,sizeof(state)},{unknown,sizeof(unknown)},{code,n},{NULL,0}}};
        void *bad=(void *)1;
        native.parts[3].bytes=4;CHECK(AT(d,67,DeserializeCompute)(d,&native,&IID_ID3D12PipelineState,&bad)==E_INVALIDARG&&!bad);native.parts[3].bytes=0;
        CHECK(!AT(d,67,DeserializeCompute)(d,&native,&IID_ID3D12PipelineState,&pso)&&pso);
    }else CHECK(!AT(d,62,CreatePso)(d,&p,0,NULL,&IID_ID3D12PipelineState,&pso));
    D3D12_RESOURCE_DESC desc={0};desc.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER;desc.Width=256;desc.Height=1;desc.DepthOrArraySize=desc.MipLevels=1;desc.SampleDesc.Count=1;desc.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR;desc.Flags=D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    D3D12_HEAP_PROPERTIES heap={0};heap.Type=D3D12_HEAP_TYPE_DEFAULT;heap.CreationNodeMask=heap.VisibleNodeMask=1;
    void *x=NULL,*y=NULL,*readback=NULL,*q=NULL,*a=NULL,*l=NULL;
    CHECK(!AT(d,27,CreateRes)(d,&heap,0,&desc,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&x));
    CHECK(!AT(d,27,CreateRes)(d,&heap,0,&desc,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&y));
    uint64_t vx=AT(x,11,Address)(x),vy=AT(y,11,Address)(y);CHECK(vx&&vy&&vx!=vy);
    heap.Type=D3D12_HEAP_TYPE_READBACK;desc.Flags=0;desc.Width=ring?7*512:1024;
    CHECK(!AT(d,27,CreateRes)(d,&heap,0,&desc,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&readback));
    D3D12_COMMAND_QUEUE_DESC qd={0};qd.Type=D3D12_COMMAND_LIST_TYPE_COMPUTE;uint32_t ld[4]={2,0,1,0};
    CHECK(!AT(d,8,CreateQueue)(d,&qd,&IID_ID3D12CommandQueue,&q)&&!AT(d,9,CreateAlloc)(d,qd.Type,&IID_ID3D12CommandAllocator,&a)&&!AT(d,73,CreateList)(d,ld,a,NULL,&IID_ID3D12GraphicsCommandList,&l));
    AT(l,25,Bind)(l,pso);AT(l,33,Bind)(l,root);AT(l,45,BindUav)(l,1,vx);
    AT(l,14,Dispatch)(l,1,1,1);CHECK(AT(l,9,NoArg)(l)==E_INVALIDARG);
    if(ring){
        void *fence=NULL;
        CHECK(!AT(d,36,CreateFence)(d,0,D3D12_FENCE_FLAG_SHARED,&IID_ID3D12Fence,&fence));
        for(unsigned i=0;i<7;i++){
            CHECK(!AT(a,8,NoArg)(a)&&!AT(l,10,ResetList)(l,a,NULL));
            AT(l,25,Bind)(l,pso);AT(l,33,Bind)(l,root);
            AT(l,45,BindUav)(l,1,vx);AT(l,45,BindUav)(l,2,vy);
            uint32_t values[2]={17+i*3,101+i*5};
            AT(l,39,Constants)(l,0,2,values,0);AT(l,14,Dispatch)(l,1,1,1);
            AT(l,15,Copy)(l,readback,i*512,x,0,256);
            AT(l,15,Copy)(l,readback,i*512+256,y,0,256);
            CHECK(!AT(l,9,NoArg)(l));void *items[]={l};AT(q,10,Execute)(q,1,items);
            CHECK(!AT(q,14,QueueFence)(q,fence,i+1));
        }
        CHECK(!AT(fence,9,Event)(fence,7,NULL));
        CHECK(AT(fence,8,Completed)(fence)==7);
        D3D12_RANGE full={0,7*512},empty={0,0};uint32_t *mapped=NULL;
        CHECK(!AT(readback,8,Map)(readback,0,&full,(void **)&mapped)&&mapped);
        for(unsigned i=0;i<7;i++)for(unsigned j=0;j<128;j++)
            CHECK(mapped[i*128+j]==(j<64?17+i*3:101+i*5));
        AT(readback,9,Unmap)(readback,0,&empty);
        AT(fence,2,Release)(fence);AT(root,2,Release)(root);AT(pso,2,Release)(pso);
        AT(l,2,Release)(l);AT(a,2,Release)(a);AT(q,2,Release)(q);
        AT(x,2,Release)(x);AT(y,2,Release)(y);AT(readback,2,Release)(readback);
        CHECK(AT(d,2,Release)(d)==0);FreeLibrary(m);
        puts("V07 ASYNC INLINE PASS batches=7 words=896 distinct-constants=14 fence=7");
        return 0;
    }
    CHECK(!AT(a,8,NoArg)(a)&&!AT(l,10,ResetList)(l,a,NULL));
    AT(l,25,Bind)(l,pso);AT(l,33,Bind)(l,root);AT(l,45,BindUav)(l,1,vx);AT(l,45,BindUav)(l,2,vy);
    uint32_t c[2]={17,29};AT(l,39,Constants)(l,0,2,c,0);AT(l,14,Dispatch)(l,1,1,1);
    AT(l,15,Copy)(l,readback,0,x,0,256);AT(l,15,Copy)(l,readback,256,y,0,256);
    c[0]=41;c[1]=57;AT(l,39,Constants)(l,0,2,c,0);AT(l,14,Dispatch)(l,1,1,1);
    AT(l,15,Copy)(l,readback,512,x,0,256);AT(l,15,Copy)(l,readback,768,y,0,256);
    CHECK(!AT(l,9,NoArg)(l));AT(root,2,Release)(root);AT(pso,2,Release)(pso);AT(x,2,Release)(x);AT(y,2,Release)(y);
    void *lists[]={l};AT(q,10,Execute)(q,1,lists);
    D3D12_RANGE full={0,1024},empty={0,0};uint32_t *mapped=NULL;CHECK(!AT(readback,8,Map)(readback,0,&full,(void **)&mapped));
    uint32_t expected[4]={17,29,41,57};for(unsigned i=0;i<256;i++)CHECK(mapped[i]==expected[i/64]);
    AT(readback,9,Unmap)(readback,0,&empty);AT(l,2,Release)(l);AT(a,2,Release)(a);AT(q,2,Release)(q);AT(readback,2,Release)(readback);
    CHECK(AT(d,2,Release)(d)==0);FreeLibrary(m);if(slot67)puts("V06 DESERIALIZE COMPUTE PASS slot=67 malformed_rejected=1");puts("V06 INLINE COMPUTE PASS dispatches=2 words=256 roots=3 snapshots=2 missing_rejected=1");return 0;
}
int main(void){
    if(getenv("WORMHOLE_NATIVE_BUFFER_TABLES"))return table_compute();
    if(getenv("WORMHOLE_NATIVE_INLINE_ROOTS"))return inline_compute();
    const char *multi_flag=getenv("WORMHOLE_NATIVE_COMPUTE_MULTI");int multi=multi_flag&&strcmp(multi_flag,"1")==0;
    const char *mixed_flag=getenv("WORMHOLE_NATIVE_COMPUTE_MIXED");int mixed=mixed_flag&&strcmp(mixed_flag,"1")==0;CHECK(!mixed||multi);
    const char *direct_flag=getenv("WORMHOLE_NATIVE_COMPUTE_DIRECT");int direct=direct_flag&&strcmp(direct_flag,"1")==0;CHECK(!direct||mixed);
    int jit=getenv("WORMHOLE_NATIVE_COMPUTE_JIT_TEST")!=NULL;CHECK(!jit||!multi);
    int ring=getenv("WORMHOLE_NATIVE_TEST_ASYNC_COMPUTE_RING")!=NULL;
    CHECK(!ring||(!multi&&!jit&&!direct));
    static uint8_t rb[128],cs[1048577],cs2[1048577];size_t nr=read_file("root.guest",rb,sizeof(rb)),nc=read_file("cs.guest",cs,sizeof(cs));CHECK(nr==88&&nc);
    HMODULE m=LoadLibraryA("d3d12_xs_native.dll");CHECK(m);
    Factory factory=(Factory)(Slot)GetProcAddress(m,"D3D12XboxCreateDevice");CHECK(factory);
    uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};void *d=NULL,*root=NULL,*pso=NULL,*pso2=NULL;
    CHECK(!factory(NULL,params,&IID_ID3D12Device,&d));
    CHECK(!AT(d,16,CreateRoot)(d,0,rb,nr,&IID_ID3D12RootSignature,&root));
    D3D12_COMPUTE_PIPELINE_STATE_DESC p={0};p.pRootSignature=(ID3D12RootSignature *)root;p.CS=(D3D12_SHADER_BYTECODE){cs,nc};
    if(jit){
        // Unsupported container must fail before compiling or creating a PSO.
        uint8_t saved=cs[0];cs[0]=0;void *bad=(void *)1;
        CHECK(AT(d,62,CreatePso)(d,&p,0,NULL,&IID_ID3D12PipelineState,&bad)==E_INVALIDARG&&!bad);
        cs[0]=saved;
    }
    CHECK(!AT(d,62,CreatePso)(d,&p,0,NULL,&IID_ID3D12PipelineState,&pso));
    // Independently created COM objects must retain a shared native pipeline.
    void *duplicate=NULL;CHECK(!AT(d,62,CreatePso)(d,&p,0,NULL,&IID_ID3D12PipelineState,&duplicate));
    CHECK(duplicate&&duplicate!=pso);CHECK(AT(pso,2,Release)(pso)==0);pso=duplicate;
    int idle=getenv("WORMHOLE_NATIVE_TEST_COMPUTE_IDLE_CACHE")!=NULL;
    if(jit||idle){
        CHECK(AT(pso,2,Release)(pso)==0);pso=NULL;
        CHECK(!AT(d,62,CreatePso)(d,&p,0,NULL,&IID_ID3D12PipelineState,&pso)&&pso);
        if(idle)puts("V06 COMPUTE IDLE RECREATE PASS");
    }
    if(multi){
        size_t n=read_file("cs2.guest",cs2,sizeof(cs2));CHECK(n);
        p.CS=(D3D12_SHADER_BYTECODE){cs2,n};
        CHECK(!AT(d,62,CreatePso)(d,&p,0,NULL,&IID_ID3D12PipelineState,&pso2));
        // Change only DXBC digest: structurally valid but not exact registered identity.
        cs2[4]^=1;void *bad=(void *)1;
        CHECK(AT(d,62,CreatePso)(d,&p,0,NULL,&IID_ID3D12PipelineState,&bad)==E_INVALIDARG&&!bad);
        cs2[4]^=1;
    }
    D3D12_RESOURCE_DESC desc={0};desc.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER;desc.Width=512;desc.Height=1;desc.DepthOrArraySize=desc.MipLevels=1;desc.SampleDesc.Count=1;desc.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR;desc.Flags=D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    D3D12_HEAP_PROPERTIES heap={0};heap.Type=D3D12_HEAP_TYPE_DEFAULT;heap.CreationNodeMask=heap.VisibleNodeMask=1;
    if(ring)desc.Width=7*256;
    void *out=NULL,*readback=NULL,*cq=NULL,*ca=NULL,*cl=NULL,*q=NULL,*a=NULL,*l=NULL;
    uint64_t retired_va=0;
    if(direct){
        D3D12_RESOURCE_ALLOCATION_INFO ai={0};CHECK(AT(d,25,AllocationInfo)(&ai,d,0,1,&desc)==&ai&&ai.SizeInBytes==65536&&ai.Alignment==65536);
        D3D12_HEAP_DESC hd={0};hd.SizeInBytes=131072;hd.Properties=heap;hd.Flags=D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS;
        void *memory=NULL,*memory2=NULL,*retired=NULL;
        CHECK(!AT(d,28,CreateMemoryHeap)(d,&hd,&IID_ID3D12Heap,&memory));
        CHECK(!AT(d,28,CreateMemoryHeap)(d,&hd,&IID_ID3D12Heap,&memory2));
        CHECK(!AT(d,29,CreatePlaced)(d,memory,0,&desc,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&retired));
        CHECK(!AT(d,29,CreatePlaced)(d,memory2,65536,&desc,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&out));
        retired_va=AT(retired,11,Address)(retired);CHECK(retired_va&&retired_va!=AT(out,11,Address)(out));
        AT(retired,2,Release)(retired);AT(memory,2,Release)(memory);AT(memory2,2,Release)(memory2);
    }else CHECK(!AT(d,27,CreateRes)(d,&heap,0,&desc,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&out));
    uint64_t va=AT(out,11,Address)(out);CHECK(va!=0);
    heap.Type=D3D12_HEAP_TYPE_READBACK;desc.Flags=0;CHECK(!AT(d,27,CreateRes)(d,&heap,0,&desc,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&readback));
    void *image=NULL,*image_read=NULL,*rtv=NULL;D3D12_CPU_DESCRIPTOR_HANDLE rtv_handle={0};
    if(direct){
        D3D12_RESOURCE_DESC im=desc;im.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D;im.Width=4;im.Height=1;
        im.Format=DXGI_FORMAT_R8G8B8A8_UNORM;im.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN;im.Flags=D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
        heap.Type=D3D12_HEAP_TYPE_DEFAULT;CHECK(!AT(d,27,CreateRes)(d,&heap,0,&im,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,&image));
        heap.Type=D3D12_HEAP_TYPE_READBACK;CHECK(!AT(d,27,CreateRes)(d,&heap,0,&desc,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&image_read));
        D3D12_DESCRIPTOR_HEAP_DESC hd={0};hd.Type=D3D12_DESCRIPTOR_HEAP_TYPE_RTV;hd.NumDescriptors=1;
        CHECK(!AT(d,14,CreateHeap)(d,&hd,&IID_ID3D12DescriptorHeap,&rtv));
        rtv_handle.ptr=AT(rtv,9,CpuHandle)(rtv);AT(d,20,CreateRtv)(d,image,NULL,rtv_handle);
    }
    D3D12_COMMAND_QUEUE_DESC qd={0};qd.Type=direct?D3D12_COMMAND_LIST_TYPE_DIRECT:D3D12_COMMAND_LIST_TYPE_COMPUTE;uint32_t ld[4]={(uint32_t)qd.Type,0,1,0};
    CHECK(!AT(d,8,CreateQueue)(d,&qd,&IID_ID3D12CommandQueue,&cq)&&!AT(d,9,CreateAlloc)(d,qd.Type,&IID_ID3D12CommandAllocator,&ca)&&!AT(d,73,CreateList)(d,ld,ca,NULL,&IID_ID3D12GraphicsCommandList,&cl));
    AT(cl,25,Bind)(cl,pso);AT(cl,33,Bind)(cl,root);AT(cl,45,BindUav)(cl,0,va+desc.Width-252);CHECK(AT(cl,9,NoArg)(cl)==E_INVALIDARG);
    if(direct){
        CHECK(!AT(ca,8,NoArg)(ca)&&!AT(cl,10,ResetList)(cl,ca,NULL));
        AT(cl,33,Bind)(cl,root);AT(cl,45,BindUav)(cl,0,retired_va);CHECK(AT(cl,9,NoArg)(cl)==E_INVALIDARG);
    }
    if(ring){
        void *fence=NULL;
        CHECK(!AT(d,36,CreateFence)(d,0,D3D12_FENCE_FLAG_SHARED,&IID_ID3D12Fence,&fence));
        for(unsigned i=0;i<7;i++){
            CHECK(!AT(ca,8,NoArg)(ca)&&!AT(cl,10,ResetList)(cl,ca,NULL));
            AT(cl,25,Bind)(cl,pso);AT(cl,33,Bind)(cl,root);
            AT(cl,45,BindUav)(cl,0,va+i*256);AT(cl,14,Dispatch)(cl,1,1,1);
            AT(cl,15,Copy)(cl,readback,i*256,out,i*256,256);
            CHECK(!AT(cl,9,NoArg)(cl));void *items[]={cl};
            AT(cq,10,Execute)(cq,1,items);
            CHECK(!AT(cq,14,QueueFence)(cq,fence,i+1));
        }
        CHECK(!AT(fence,9,Event)(fence,7,NULL));
        CHECK(AT(fence,8,Completed)(fence)==7);
        D3D12_RANGE full={0,7*256},empty={0,0};uint32_t *mapped=NULL;
        CHECK(!AT(readback,8,Map)(readback,0,&full,(void **)&mapped)&&mapped);
        for(unsigned i=0;i<7*64;i++)CHECK(mapped[i]==40u);
        AT(readback,9,Unmap)(readback,0,&empty);
        AT(fence,2,Release)(fence);AT(root,2,Release)(root);AT(pso,2,Release)(pso);
        AT(cl,2,Release)(cl);AT(ca,2,Release)(ca);AT(cq,2,Release)(cq);
        AT(out,2,Release)(out);AT(readback,2,Release)(readback);
        CHECK(AT(d,2,Release)(d)==0);FreeLibrary(m);
        puts("V07 ASYNC COMPUTE RING PASS batches=7 words=448 distinct-addresses=7 fence=7");
        return 0;
    }
    if(getenv("WORMHOLE_NATIVE_TEST_VA_INDEX")){
        CHECK(!multi&&!jit);
        D3D12_HEAP_DESC hd={0};hd.SizeInBytes=48u*65536u;
        hd.Properties.Type=D3D12_HEAP_TYPE_DEFAULT;
        hd.Properties.CreationNodeMask=hd.Properties.VisibleNodeMask=1;
        hd.Flags=D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS;
        D3D12_RESOURCE_DESC shape=desc;shape.Flags=D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        void *memory=NULL,*resources[48]={0};uint64_t addresses[48];
        CHECK(!AT(d,28,CreateMemoryHeap)(d,&hd,&IID_ID3D12Heap,&memory));
        for(unsigned i=0;i<48;i++){
            CHECK(!AT(d,29,CreatePlaced)(d,memory,i*65536u,&shape,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&resources[i]));
            addresses[i]=AT(resources[i],11,Address)(resources[i]);
            CHECK(addresses[i]&&(!i||addresses[i]>addresses[i-1]));
        }
        for(unsigned i=1;i<48;i+=2)CHECK(AT(resources[i],2,Release)(resources[i])==0);
        for(unsigned i=0;i<48;i++){
            CHECK(!AT(ca,8,NoArg)(ca)&&!AT(cl,10,ResetList)(cl,ca,NULL));
            AT(cl,33,Bind)(cl,root);AT(cl,45,BindUav)(cl,0,addresses[i]+256);
            CHECK(AT(cl,9,NoArg)(cl)==(i%2?E_INVALIDARG:S_OK));
        }
        CHECK(!AT(ca,8,NoArg)(ca)&&!AT(cl,10,ResetList)(cl,ca,NULL));
        AT(cl,33,Bind)(cl,root);AT(cl,45,BindUav)(cl,0,addresses[0]+512);
        CHECK(AT(cl,9,NoArg)(cl)==E_INVALIDARG);
        CHECK(!AT(ca,8,NoArg)(ca)&&!AT(cl,10,ResetList)(cl,ca,NULL));
        AT(cl,33,Bind)(cl,root);AT(cl,45,BindUav)(cl,0,addresses[0]);
        CHECK(AT(resources[0],2,Release)(resources[0])==1);
        CHECK(!AT(cl,9,NoArg)(cl));
        CHECK(!AT(ca,8,NoArg)(ca)&&!AT(cl,10,ResetList)(cl,ca,NULL));
        AT(cl,33,Bind)(cl,root);AT(cl,45,BindUav)(cl,0,addresses[0]);
        CHECK(AT(cl,9,NoArg)(cl)==E_INVALIDARG);
        for(unsigned i=2;i<48;i+=2)CHECK(AT(resources[i],2,Release)(resources[i])==0);
        CHECK(AT(memory,2,Release)(memory)==0);
        puts("V06 VA INDEX PASS live=24 stale=25 padding=1 retained=1");
    }
    if(getenv("WORMHOLE_NATIVE_TEST_COMMAND_STORAGE")){
        CHECK(!multi&&!jit);
        const unsigned counts[]={1,5,17,64,1};
        D3D12_RANGE empty={0,0};
        for(unsigned pass=0;pass<sizeof(counts)/sizeof(counts[0]);pass++){
            unsigned n=counts[pass];
            CHECK(!AT(ca,8,NoArg)(ca)&&!AT(cl,10,ResetList)(cl,ca,NULL));
            AT(cl,25,Bind)(cl,pso);AT(cl,33,Bind)(cl,root);
            for(unsigned i=0;i<n;i++){
                unsigned offset=(i&1)*256;
                AT(cl,45,BindUav)(cl,0,va+offset);AT(cl,14,Dispatch)(cl,1,1,1);
                AT(cl,15,Copy)(cl,readback,i*4,out,offset,4);
            }
            CHECK(!AT(cl,9,NoArg)(cl));void *items[]={cl};AT(cq,10,Execute)(cq,1,items);
            D3D12_RANGE written={0,n*4};uint32_t *values=NULL;
            CHECK(!AT(readback,8,Map)(readback,0,&written,(void **)&values)&&values);
            for(unsigned i=0;i<n;i++)CHECK(values[i]==40u);
            AT(readback,9,Unmap)(readback,0,&empty);
        }
        CHECK(!AT(ca,8,NoArg)(ca)&&!AT(cl,10,ResetList)(cl,ca,NULL));
        AT(cl,25,Bind)(cl,pso);AT(cl,33,Bind)(cl,root);AT(cl,45,BindUav)(cl,0,va);
        for(unsigned i=0;i<65;i++)AT(cl,14,Dispatch)(cl,1,1,1);
        CHECK(AT(cl,9,NoArg)(cl)==E_INVALIDARG);
        puts("V06 COMMAND STORAGE PASS dispatches=88 reset_reuse=4 overflow_rejected=1 mixed_readback=88");
    }
    if(multi){
        CHECK(!AT(ca,8,NoArg)(ca)&&!AT(cl,10,ResetList)(cl,ca,NULL));
        AT(cl,33,Bind)(cl,root);AT(cl,25,Bind)(cl,pso);AT(cl,45,BindUav)(cl,0,va);
        AT(cl,14,Dispatch)(cl,1,1,1);
        if(mixed)AT(cl,15,Copy)(cl,readback,0,out,0,256);
        if(direct){
            FLOAT color[4]={0,1,0,1};AT(cl,52,ClearRtv)(cl,rtv_handle,color,0,NULL);
            D3D12_RESOURCE_BARRIER b={0};b.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;b.Transition.pResource=(ID3D12Resource *)image;
            b.Transition.Subresource=D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;b.Transition.StateBefore=D3D12_RESOURCE_STATE_RENDER_TARGET;b.Transition.StateAfter=D3D12_RESOURCE_STATE_COPY_SOURCE;
            AT(cl,26,Barrier)(cl,1,&b);
            D3D12_TEXTURE_COPY_LOCATION from={0},to={0};from.pResource=(ID3D12Resource *)image;from.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
            to.pResource=(ID3D12Resource *)image_read;to.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT;
            to.PlacedFootprint.Footprint=(D3D12_SUBRESOURCE_FOOTPRINT){DXGI_FORMAT_R8G8B8A8_UNORM,4,1,1,256};
            AT(cl,16,TextureCopy)(cl,&to,0,0,0,&from,NULL);
        }
        // Mixed mode overwrites the same physical address, so an incorrectly
        // reordered copy cannot produce both independent expected values.
        AT(cl,25,Bind)(cl,pso2);AT(cl,45,BindUav)(cl,0,va+(mixed?0:256));AT(cl,14,Dispatch)(cl,1,1,1);
        if(mixed)AT(cl,15,Copy)(cl,readback,256,out,0,256);
        CHECK(!AT(cl,9,NoArg)(cl));AT(pso,2,Release)(pso);pso=NULL;AT(pso2,2,Release)(pso2);
        void *lists[]={cl};AT(cq,10,Execute)(cq,1,lists);
    }else{
        for(unsigned i=0;i<2;i++){
            CHECK(!AT(ca,8,NoArg)(ca)&&!AT(cl,10,ResetList)(cl,ca,NULL));
            AT(cl,25,Bind)(cl,pso);AT(cl,33,Bind)(cl,root);AT(cl,45,BindUav)(cl,0,va+i*256);
            AT(cl,14,Dispatch)(cl,1,1,1);CHECK(!AT(cl,9,NoArg)(cl));void *lists[]={cl};AT(cq,10,Execute)(cq,1,lists);
        }
    }
    AT(root,2,Release)(root);if(pso)AT(pso,2,Release)(pso);AT(cl,2,Release)(cl);AT(ca,2,Release)(ca);AT(cq,2,Release)(cq);
    if(!mixed){
        qd.Type=D3D12_COMMAND_LIST_TYPE_COPY;ld[0]=D3D12_COMMAND_LIST_TYPE_COPY;
        CHECK(!AT(d,8,CreateQueue)(d,&qd,&IID_ID3D12CommandQueue,&q)&&!AT(d,9,CreateAlloc)(d,qd.Type,&IID_ID3D12CommandAllocator,&a)&&!AT(d,73,CreateList)(d,ld,a,NULL,&IID_ID3D12GraphicsCommandList,&l));
        AT(l,15,Copy)(l,readback,0,out,0,512);CHECK(!AT(l,9,NoArg)(l));void *lists[]={l};AT(q,10,Execute)(q,1,lists);
    }
    D3D12_RANGE full={0,512},empty={0,0};uint32_t *mapped=NULL;CHECK(!AT(readback,8,Map)(readback,0,&full,(void **)&mapped));for(unsigned i=0;i<128;i++)CHECK(mapped[i]==(jit?57u:multi&&i>=64?41u:40u));AT(readback,9,Unmap)(readback,0,&empty);
    if(direct){CHECK(!AT(image_read,8,Map)(image_read,0,&full,(void **)&mapped));for(unsigned i=0;i<4;i++)CHECK(mapped[i]==0xff00ff00u);AT(image_read,9,Unmap)(image_read,0,&empty);AT(rtv,2,Release)(rtv);AT(image,2,Release)(image);AT(image_read,2,Release)(image_read);}
    AT(out,2,Release)(out);AT(readback,2,Release)(readback);if(!mixed){AT(l,2,Release)(l);AT(a,2,Release)(a);AT(q,2,Release)(q);}CHECK(AT(d,2,Release)(d)==0);FreeLibrary(m);
    if(jit)puts("V06 XBOX JIT COMPUTE PASS dispatches=2 words=128 rejected=1 recompiled=0");else if(direct)puts("V06 XBOX MIXED DIRECT PASS dispatches=2 copies=2 pixels=4 words=128");else if(mixed)puts("V06 XBOX MIXED COMPUTE PASS dispatches=2 copies=2 words=128 ordered=1");else if(multi)puts("V06 XBOX MULTI COMPUTE PASS dispatches=2 pipelines=2 words=128 unknown_rejected=1 retained=2");else puts("V06Q XBOX COMPUTE PASS dispatches=2 words=128 invalid_va_rejected=1");return 0;
}
