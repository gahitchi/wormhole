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
#define CHECK(x) do{if(!(x)){fprintf(stderr,"typed compute failed line %d\n",__LINE__);return 1;}}while(0)
typedef HRESULT (WINAPI *Factory)(void *,const void *,const GUID *,void **);
typedef HRESULT (WINAPI *CreateRoot)(void *,UINT,const void *,SIZE_T,const GUID *,void **);
typedef HRESULT (WINAPI *CreatePipeline)(void *,const D3D12_COMPUTE_PIPELINE_STATE_DESC *,UINT,const void *,const GUID *,void **);
typedef HRESULT (WINAPI *CreateRes)(void *,const D3D12_HEAP_PROPERTIES *,D3D12_HEAP_FLAGS,const D3D12_RESOURCE_DESC *,D3D12_RESOURCE_STATES,const D3D12_CLEAR_VALUE *,const GUID *,void **);
typedef HRESULT (WINAPI *CreateHeap)(void *,const D3D12_DESCRIPTOR_HEAP_DESC *,const GUID *,void **);
typedef HRESULT (WINAPI *CreateQueue)(void *,const D3D12_COMMAND_QUEUE_DESC *,const GUID *,void **);
typedef HRESULT (WINAPI *CreateAlloc)(void *,D3D12_COMMAND_LIST_TYPE,const GUID *,void **);
typedef HRESULT (WINAPI *CreateList)(void *,const uint32_t *,void *,void *,const GUID *,void **);
typedef HRESULT (WINAPI *Map)(void *,UINT,const D3D12_RANGE *,void **);
typedef void (WINAPI *Unmap)(void *,UINT,const D3D12_RANGE *);
typedef UINT64 (WINAPI *Handle)(void *);
typedef ULONG (WINAPI *Release)(void *);
typedef HRESULT (WINAPI *NoArg)(void *);
typedef void (WINAPI *Srv)(void *,void *,const D3D12_SHADER_RESOURCE_VIEW_DESC *,D3D12_CPU_DESCRIPTOR_HANDLE);
typedef void (WINAPI *Uav)(void *,void *,void *,const D3D12_UNORDERED_ACCESS_VIEW_DESC *,D3D12_CPU_DESCRIPTOR_HANDLE);
typedef void (WINAPI *Bind)(void *,void *);
typedef void (WINAPI *BindHeaps)(void *,UINT,void *const *);
typedef void (WINAPI *BindTable)(void *,UINT,D3D12_GPU_DESCRIPTOR_HANDLE);
typedef void (WINAPI *Dispatch)(void *,UINT,UINT,UINT);
typedef void (WINAPI *Barrier)(void *,UINT,const D3D12_RESOURCE_BARRIER *);
typedef void (WINAPI *CopyTex)(void *,const D3D12_TEXTURE_COPY_LOCATION *,UINT,UINT,UINT,const D3D12_TEXTURE_COPY_LOCATION *,const D3D12_BOX *);
typedef void (WINAPI *Execute)(void *,UINT,void *const *);
typedef HRESULT (WINAPI *ResetList)(void *,void *,void *);
typedef HRESULT (WINAPI *CreateFence)(void *,UINT64,D3D12_FENCE_FLAGS,const GUID *,void **);
typedef HRESULT (WINAPI *QueueFence)(void *,void *,UINT64);
typedef HRESULT (WINAPI *MemoryHeap)(void *,const D3D12_HEAP_DESC *,const GUID *,void **);
typedef HRESULT (WINAPI *Placed)(void *,void *,UINT64,const D3D12_RESOURCE_DESC *,D3D12_RESOURCE_STATES,const D3D12_CLEAR_VALUE *,const GUID *,void **);
typedef void (WINAPI *Cbv)(void *,const D3D12_CONSTANT_BUFFER_VIEW_DESC *,D3D12_CPU_DESCRIPTOR_HANDLE);
typedef void (WINAPI *CopyBuffer)(void *,void *,UINT64,void *,UINT64,UINT64);
static void transition(void *list,void *image,D3D12_RESOURCE_STATES a,D3D12_RESOURCE_STATES b){
    D3D12_RESOURCE_BARRIER barrier={.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION};
    barrier.Transition.pResource=image;barrier.Transition.Subresource=D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
    barrier.Transition.StateBefore=a;barrier.Transition.StateAfter=b;AT(list,26,Barrier)(list,1,&barrier);
}
static void transfer(void *list,void *buffer,UINT64 offset,void *image,int upload){
    D3D12_TEXTURE_COPY_LOCATION a={.pResource=buffer,.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT};
    a.PlacedFootprint.Offset=offset;a.PlacedFootprint.Footprint=(D3D12_SUBRESOURCE_FOOTPRINT){DXGI_FORMAT_R32G32B32A32_FLOAT,8,2,1,256};
    D3D12_TEXTURE_COPY_LOCATION b={.pResource=image,.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX};
    AT(list,16,CopyTex)(list,upload?&b:&a,0,0,0,upload?&a:&b,NULL);
}
int main(void){
    HMODULE dll=LoadLibraryW(L"d3d12_xs.dll");CHECK(dll);
    Factory create=(Factory)(Slot)GetProcAddress(dll,"D3D12XboxCreateDevice");CHECK(create);
    uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};
    void *dev=NULL;CHECK(create(NULL,params,&IID_ID3D12Device,&dev)==S_OK&&dev);
    static const uint32_t root_bytes[]={0x43425844,0,0,0,0,1,128,1,36,0x30535452,84,
        1,1,24,0,0,0,0,0,36,2,44,0,1,3,1,2,1,1,5,1,0};
    static const uint32_t sampler_root[]={0x43425844,0,0,0,0,1,180,1,36,0x30535452,136,
        1,1,24,1,84,0,0,0,36,2,44,0,1,3,1,2,1,1,5,1,0,
        0x15,3,3,3,0,1,8,0,0,0x3f800000,7,1,0};
    static const uint32_t uniform_root[]={0x43425844,0,0,0,0,1,200,1,36,0x30535452,156,
        1,1,24,1,104,0,0,0,36,3,44,0,1,3,1,2,1,1,5,1,0,2,1,7,0,1,
        0x15,3,3,3,0,1,8,0,0,0x3f800000,7,1,0};
    int sampler=getenv("WORMHOLE_TEST_TYPED_SAMPLER")!=NULL;
    int uniform=getenv("WORMHOLE_TEST_TYPED_UNIFORM")!=NULL;
    CHECK(!uniform||sampler);CHECK(sizeof(uniform_root)==200);
    static const char shader[]="public synthetic float image table";
    void *root=NULL,*pipe=NULL,*heap=NULL,*queue=NULL,*alloc=NULL,*list=NULL;
    CHECK(sizeof(root_bytes)==128);
    CHECK(sizeof(sampler_root)==180);
    CHECK(AT(dev,16,CreateRoot)(dev,0,uniform?uniform_root:sampler?sampler_root:root_bytes,
        uniform?sizeof(uniform_root):sampler?sizeof(sampler_root):sizeof(root_bytes),&IID_ID3D12RootSignature,&root)==S_OK);
    D3D12_COMPUTE_PIPELINE_STATE_DESC p={.pRootSignature=root,.CS={shader,sizeof(shader)-1}};
    CHECK(AT(dev,62,CreatePipeline)(dev,&p,0,NULL,&IID_ID3D12PipelineState,&pipe)==S_OK);
    D3D12_DESCRIPTOR_HEAP_DESC hd={.Type=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,.NumDescriptors=4,.Flags=D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE};
    CHECK(AT(dev,14,CreateHeap)(dev,&hd,&IID_ID3D12DescriptorHeap,&heap)==S_OK);
    UINT64 cpu=AT(heap,9,Handle)(heap)+32,gpu=AT(heap,10,Handle)(heap)+32;
    D3D12_RESOURCE_DESC bd={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=2048,.Height=1,.DepthOrArraySize=1,.MipLevels=1,.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    D3D12_HEAP_PROPERTIES hp={.Type=D3D12_HEAP_TYPE_UPLOAD,.CreationNodeMask=1,.VisibleNodeMask=1};
    void *up=NULL,*down=NULL,*images[4]={0},*memory_heap=NULL,*constant=NULL;
    if(uniform)bd.Width=2560;
    CHECK(AT(dev,27,CreateRes)(dev,&hp,0,&bd,D3D12_RESOURCE_STATE_GENERIC_READ,NULL,&IID_ID3D12Resource,&up)==S_OK);
    hp.Type=D3D12_HEAP_TYPE_READBACK;bd.Width=1024;
    CHECK(AT(dev,27,CreateRes)(dev,&hp,0,&bd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&down)==S_OK);
    hp.Type=D3D12_HEAP_TYPE_DEFAULT;
    if(uniform){
        D3D12_HEAP_DESC mem={.SizeInBytes=131072,.Properties=hp,.Flags=D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS};
        bd.Flags=D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        CHECK(AT(dev,28,MemoryHeap)(dev,&mem,&IID_ID3D12Heap,&memory_heap)==S_OK);
        CHECK(AT(dev,29,Placed)(dev,memory_heap,65536,&bd,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&constant)==S_OK);
    }
    D3D12_RESOURCE_DESC im={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=8,.Height=2,.DepthOrArraySize=1,.MipLevels=1,.Format=DXGI_FORMAT_R32G32B32A32_FLOAT,.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN};
    for(unsigned i=0;i<4;i++){im.Flags=(i&1)?D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS:0;
        CHECK(AT(dev,27,CreateRes)(dev,&hp,0,&im,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&images[i])==S_OK);}
    D3D12_RANGE empty={0,0},full={0,uniform?2560:2048};void *mapped=NULL;
    CHECK(AT(up,8,Map)(up,0,&empty,&mapped)==S_OK&&mapped);memset(mapped,0,full.End);
    for(unsigned i=0;i<4;i++)for(unsigned y=0;y<2;y++)for(unsigned k=0;k<32;k++){
        float f=(float)(i*64+y*32+k)-30.0f;memcpy((unsigned char *)mapped+512*i+256*y+4*k,&f,4);
    }
    if(uniform)for(unsigned i=0;i<2;i++)for(unsigned k=0;k<4;k++){
        float f=i?-3.0f:8.0f;memcpy((unsigned char *)mapped+2048+256*i+4*k,&f,4);
    }
    AT(up,9,Unmap)(up,0,&full);
    D3D12_COMMAND_LIST_TYPE type=getenv("WORMHOLE_TEST_TYPED_COMPUTE_QUEUE")?D3D12_COMMAND_LIST_TYPE_COMPUTE:D3D12_COMMAND_LIST_TYPE_DIRECT;
    D3D12_COMMAND_QUEUE_DESC q={.Type=type};
    uint32_t ld[4]={type,0,1,0};
    CHECK(AT(dev,8,CreateQueue)(dev,&q,&IID_ID3D12CommandQueue,&queue)==S_OK);
    CHECK(AT(dev,9,CreateAlloc)(dev,q.Type,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
    CHECK(AT(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
    /* Both missing table and heap rebinding invalidate the pending table. */
    AT(list,25,Bind)(list,pipe);AT(list,33,Bind)(list,root);AT(list,14,Dispatch)(list,8,2,1);
    CHECK(AT(list,9,NoArg)(list)==E_INVALIDARG);
    CHECK(AT(alloc,8,NoArg)(alloc)==S_OK&&AT(list,10,ResetList)(list,alloc,NULL)==S_OK);
    AT(list,25,Bind)(list,pipe);AT(list,33,Bind)(list,root);AT(list,32,BindHeaps)(list,1,&heap);
    AT(list,35,BindTable)(list,0,(D3D12_GPU_DESCRIPTOR_HANDLE){gpu});
    AT(list,32,BindHeaps)(list,0,NULL);AT(list,14,Dispatch)(list,8,2,1);
    CHECK(AT(list,9,NoArg)(list)==E_INVALIDARG);
    CHECK(AT(alloc,8,NoArg)(alloc)==S_OK&&AT(list,10,ResetList)(list,alloc,NULL)==S_OK);
    if(uniform)AT(list,15,CopyBuffer)(list,constant,256,up,2048,512);
    for(unsigned i=0;i<4;i++){transfer(list,up,512*i,images[i],1);transition(list,images[i],D3D12_RESOURCE_STATE_COPY_DEST,
        (i&1)?D3D12_RESOURCE_STATE_UNORDERED_ACCESS:D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);}
    AT(list,25,Bind)(list,pipe);AT(list,33,Bind)(list,root);AT(list,32,BindHeaps)(list,1,&heap);
    D3D12_SHADER_RESOURCE_VIEW_DESC srv={.Format=im.Format,.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE2D,.Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,.Texture2D={.MipLevels=1}};
    D3D12_UNORDERED_ACCESS_VIEW_DESC uav={.Format=im.Format,.ViewDimension=D3D12_UAV_DIMENSION_TEXTURE2D};
    for(unsigned i=0;i<2;i++){
        AT(dev,18,Srv)(dev,images[2*i],&srv,(D3D12_CPU_DESCRIPTOR_HANDLE){cpu+64});
        AT(dev,19,Uav)(dev,images[2*i+1],NULL,&uav,(D3D12_CPU_DESCRIPTOR_HANDLE){cpu});
        if(uniform){
            UINT64 va=AT(constant,11,Handle)(constant);CHECK(va);
            D3D12_CONSTANT_BUFFER_VIEW_DESC cbv={.BufferLocation=va+256+256*i,.SizeInBytes=256};
            AT(dev,17,Cbv)(dev,&cbv,(D3D12_CPU_DESCRIPTOR_HANDLE){cpu+32});
        }
        AT(list,35,BindTable)(list,0,(D3D12_GPU_DESCRIPTOR_HANDLE){gpu});
        AT(list,14,Dispatch)(list,8,2,1);
    }
    /* First recorded batch must not observe the later descriptor writes. */
    for(unsigned i=0;i<2;i++){
        transition(list,images[2*i+1],D3D12_RESOURCE_STATE_UNORDERED_ACCESS,D3D12_RESOURCE_STATE_COPY_SOURCE);
        transfer(list,down,512*i,images[2*i+1],0);
    }
    CHECK(AT(list,9,NoArg)(list)==S_OK);
    AT(heap,2,Release)(heap);AT(pipe,2,Release)(pipe);AT(root,2,Release)(root);
    if(type==D3D12_COMMAND_LIST_TYPE_COMPUTE){
        /* Deferred snapshot retains typed batch after original list dies. */
        void *fence=NULL,*signaler=NULL;
        CHECK(AT(dev,36,CreateFence)(dev,0,D3D12_FENCE_FLAG_NONE,&IID_ID3D12Fence,&fence)==S_OK);
        q.Type=D3D12_COMMAND_LIST_TYPE_DIRECT;
        CHECK(AT(dev,8,CreateQueue)(dev,&q,&IID_ID3D12CommandQueue,&signaler)==S_OK);
        CHECK(AT(queue,15,QueueFence)(queue,fence,1)==S_OK);
        AT(queue,10,Execute)(queue,1,&list);
        CHECK(AT(alloc,8,NoArg)(alloc)==E_FAIL);
        CHECK(!AT(list,2,Release)(list));list=NULL;
        CHECK(AT(signaler,14,QueueFence)(signaler,fence,1)==S_OK);
        CHECK(AT(alloc,8,NoArg)(alloc)==S_OK);
        CHECK(!AT(signaler,2,Release)(signaler));CHECK(!AT(fence,2,Release)(fence));
        puts("V07 PRODUCTION TYPED DEFERRED PASS list_released=1 allocator_retained=1");
    }else AT(queue,10,Execute)(queue,1,&list);
    full.End=1024;mapped=NULL;CHECK(AT(down,8,Map)(down,0,&full,&mapped)==S_OK&&mapped);
    for(unsigned i=0;i<2;i++)for(unsigned y=0;y<2;y++)for(unsigned k=0;k<32;k++){
        float f;memcpy(&f,(unsigned char *)mapped+512*i+256*y+4*k,4);
        float expected=((float)(i*128+y*32+k)-30.0f)*2.0f+1.0f;
        /* Halfway between texel centers, clamp at the last column. */
        if(sampler&&k/4<7)expected+=4.0f;
        if(uniform)expected+=i?-3.0f:8.0f;
        CHECK(f==expected);
    }
    AT(down,9,Unmap)(down,0,&empty);
    if(list)CHECK(!AT(list,2,Release)(list));
    for(unsigned i=0;i<4;i++)CHECK(!AT(images[i],2,Release)(images[i]));
    if(uniform){CHECK(!AT(constant,2,Release)(constant));CHECK(!AT(memory_heap,2,Release)(memory_heap));}
    CHECK(!AT(up,2,Release)(up));CHECK(!AT(down,2,Release)(down));CHECK(!AT(alloc,2,Release)(alloc));CHECK(!AT(queue,2,Release)(queue));CHECK(!AT(dev,2,Release)(dev));
    if(sampler)puts("V07 STATIC SAMPLER PASS linear_midpoints=112 clamp_edges=16");
    if(uniform)puts("V07 NATIVE CBV PASS placed_offset=65536 ranges=256,512 exact_floats=128");
    printf("V07 PRODUCTION TYPED COMPUTE PASS dispatches=2 exact_floats=128 snapshot_overwrite=1 queue=%u invalid=2\n",(unsigned)type);
    return 0;
}
