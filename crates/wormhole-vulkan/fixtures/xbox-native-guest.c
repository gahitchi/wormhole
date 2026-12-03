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
typedef UINT64 (WINAPI *GpuHandle)(void *);
typedef UINT (WINAPI *Increment)(void *,D3D12_DESCRIPTOR_HEAP_TYPE);
typedef UINT64 (WINAPI *Address)(void *);
typedef void (WINAPI *CreateCbv)(void *,const D3D12_CONSTANT_BUFFER_VIEW_DESC *,D3D12_CPU_DESCRIPTOR_HANDLE);
typedef void (WINAPI *CreateSrv)(void *,void *,const D3D12_SHADER_RESOURCE_VIEW_DESC *,D3D12_CPU_DESCRIPTOR_HANDLE);
typedef void (WINAPI *CreateUav)(void *,void *,void *,const D3D12_UNORDERED_ACCESS_VIEW_DESC *,D3D12_CPU_DESCRIPTOR_HANDLE);
typedef void (WINAPI *CreateSampler)(void *,const D3D12_SAMPLER_DESC *,D3D12_CPU_DESCRIPTOR_HANDLE);
typedef void (WINAPI *CopyDescriptors)(void *,UINT,const D3D12_CPU_DESCRIPTOR_HANDLE *,const UINT *,UINT,const D3D12_CPU_DESCRIPTOR_HANDLE *,const UINT *,D3D12_DESCRIPTOR_HEAP_TYPE);
typedef void (WINAPI *CopySimple)(void *,UINT,D3D12_CPU_DESCRIPTOR_HANDLE,D3D12_CPU_DESCRIPTOR_HANDLE,D3D12_DESCRIPTOR_HEAP_TYPE);
typedef void (WINAPI *BindHeaps)(void *,UINT,void *const *);
typedef void (WINAPI *BindTable)(void *,UINT,D3D12_GPU_DESCRIPTOR_HANDLE);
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
/* Real PE descriptor methods; no shader-table execution claimed here. */
static int descriptor_metadata(void *dev){
    D3D12_DESCRIPTOR_HEAP_DESC hd={0};hd.Type=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;hd.NumDescriptors=4096;
    void *cpu=NULL,*gpu=NULL,*sampler=NULL,*buffer=NULL,*alloc=NULL,*list=NULL;
    if(AT(dev,14,CreateHeap)(dev,&hd,&IID_ID3D12DescriptorHeap,&cpu))return 1;
    hd.Flags=D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE;
    if(AT(dev,14,CreateHeap)(dev,&hd,&IID_ID3D12DescriptorHeap,&gpu))return 2;
    hd.Type=D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER;hd.NumDescriptors=2;
    if(AT(dev,14,CreateHeap)(dev,&hd,&IID_ID3D12DescriptorHeap,&sampler))return 3;
    UINT stride=AT(dev,15,Increment)(dev,D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    if(stride!=32||AT(cpu,10,GpuHandle)(cpu)||!AT(gpu,10,GpuHandle)(gpu)||AT(gpu,10,GpuHandle)(gpu)==AT(gpu,9,CpuHandle)(gpu))return 4;
    D3D12_RESOURCE_DESC rd={0};rd.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER;rd.Width=1024;rd.Height=1;rd.DepthOrArraySize=rd.MipLevels=1;rd.SampleDesc.Count=1;rd.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR;rd.Flags=D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    D3D12_HEAP_PROPERTIES hp={0};hp.Type=D3D12_HEAP_TYPE_DEFAULT;hp.CreationNodeMask=hp.VisibleNodeMask=1;
    if(AT(dev,27,CreateRes)(dev,&hp,0,&rd,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&buffer))return 5;
    D3D12_CPU_DESCRIPTOR_HANDLE base={AT(cpu,9,CpuHandle)(cpu)},dest={AT(gpu,9,CpuHandle)(gpu)+4093*stride};
    D3D12_CPU_DESCRIPTOR_HANDLE entries[3]={{base.ptr},{base.ptr+stride},{base.ptr+2*stride}};
    D3D12_CONSTANT_BUFFER_VIEW_DESC cb={AT(buffer,11,Address)(buffer),256};if(!cb.BufferLocation)return 6;
    AT(dev,17,CreateCbv)(dev,&cb,entries[0]);
    D3D12_SHADER_RESOURCE_VIEW_DESC srv={0};srv.Format=DXGI_FORMAT_R32_TYPELESS;srv.ViewDimension=D3D12_SRV_DIMENSION_BUFFER;srv.Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING;srv.Buffer.FirstElement=64;srv.Buffer.NumElements=64;srv.Buffer.Flags=D3D12_BUFFER_SRV_FLAG_RAW;
    AT(dev,18,CreateSrv)(dev,buffer,&srv,entries[1]);
    D3D12_UNORDERED_ACCESS_VIEW_DESC uav={0};uav.ViewDimension=D3D12_UAV_DIMENSION_BUFFER;uav.Buffer.FirstElement=16;uav.Buffer.NumElements=16;uav.Buffer.StructureByteStride=16;
    AT(dev,19,CreateUav)(dev,buffer,NULL,&uav,entries[2]);
    /* Exercise contiguous overlap in both directions with distinguishable
       resources and empty slots. Reference counts independently observe
       snapshot semantics without relying on pointer identity of metadata. */
    void *other=NULL;
    if(AT(dev,27,CreateRes)(dev,&hp,0,&rd,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&other))return 13;
    D3D12_CPU_DESCRIPTOR_HANDLE slots[6];
    for(unsigned i=0;i<6;i++)slots[i].ptr=base.ptr+(8+i)*stride;
    AT(dev,24,CopySimple)(dev,1,slots[0],entries[0],D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    D3D12_CONSTANT_BUFFER_VIEW_DESC ocb={AT(other,11,Address)(other),256};
    if(!ocb.BufferLocation)return 14;
    AT(dev,17,CreateCbv)(dev,&ocb,slots[1]);
    AT(dev,24,CopySimple)(dev,3,slots[1],slots[0],D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    /* [A,B,empty,empty] -> [A,A,B,empty] */
    AT(buffer,1,Release)(buffer);AT(other,1,Release)(other);
    if(AT(buffer,2,Release)(buffer)!=6||AT(other,2,Release)(other)!=2)return 15;
    AT(dev,24,CopySimple)(dev,3,slots[0],slots[1],D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    /* [A,A,B,empty] -> [A,B,empty,empty] */
    AT(buffer,1,Release)(buffer);AT(other,1,Release)(other);
    if(AT(buffer,2,Release)(buffer)!=5||AT(other,2,Release)(other)!=2)return 16;
    AT(dev,24,CopySimple)(dev,2,slots[0],slots[0],D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    AT(buffer,1,Release)(buffer);AT(other,1,Release)(other);
    if(AT(buffer,2,Release)(buffer)!=5||AT(other,2,Release)(other)!=2)return 17;
    AT(dev,24,CopySimple)(dev,2,slots[0],slots[4],D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    if(AT(other,2,Release)(other)!=0)return 18;
    puts("V06 DESCRIPTOR OVERLAP PASS directions=2 self=1 empty=1 refs=exact");
    if(getenv("WORMHOLE_NATIVE_TEST_DESCRIPTOR_INDEX")){
        /* Grow the live range index, remove interior entries, then look
           up surviving heaps and append fresh monotonic handles. */
        D3D12_DESCRIPTOR_HEAP_DESC single={0};single.Type=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;single.NumDescriptors=1;
        void *many[48]={0};
        SIZE_T last=0;
        for(unsigned i=0;i<48;i++){
            if(AT(dev,14,CreateHeap)(dev,&single,&IID_ID3D12DescriptorHeap,&many[i]))return 19;
            SIZE_T address=AT(many[i],9,CpuHandle)(many[i]);
            if(address<=last)return 20;
            last=address;
        }
        for(unsigned i=1;i<48;i+=2){if(AT(many[i],2,Release)(many[i]))return 21;many[i]=NULL;}
        for(unsigned i=0;i<48;i+=2){
            D3D12_CPU_DESCRIPTOR_HANDLE h={AT(many[i],9,CpuHandle)(many[i])};
            AT(dev,24,CopySimple)(dev,1,h,entries[0],D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
        }
        AT(buffer,1,Release)(buffer);
        if(AT(buffer,2,Release)(buffer)!=28)return 22;
        for(unsigned i=0;i<48;i+=2)if(AT(many[i],2,Release)(many[i]))return 23;
        if(AT(dev,14,CreateHeap)(dev,&single,&IID_ID3D12DescriptorHeap,&many[0]))return 24;
        if(AT(many[0],9,CpuHandle)(many[0])<=last||AT(many[0],2,Release)(many[0]))return 25;
        /* Exercise both sides of the stack/heap snapshot threshold. */
        D3D12_CPU_DESCRIPTOR_HANDLE sources[33],target={base.ptr+64*stride},empty={base.ptr+128*stride};
        for(unsigned i=0;i<33;i++)sources[i]=entries[0];
        for(UINT n=32;n<=33;n++){
            AT(dev,23,CopyDescriptors)(dev,1,&target,&n,n,sources,NULL,D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
            AT(buffer,1,Release)(buffer);
            if(AT(buffer,2,Release)(buffer)!=4+n)return 26;
            AT(dev,24,CopySimple)(dev,n,target,empty,D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
            AT(buffer,1,Release)(buffer);
            if(AT(buffer,2,Release)(buffer)!=4)return 27;
        }
        puts("V06 DESCRIPTOR INDEX PASS heaps=48 retired=48 stack=32 heap=33 refs=exact");
    }
    UINT three=3;
    AT(dev,23,CopyDescriptors)(dev,1,&dest,&three,3,entries,NULL,D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    D3D12_CPU_DESCRIPTOR_HANDLE s={AT(sampler,9,CpuHandle)(sampler)},s2={s.ptr+AT(dev,15,Increment)(dev,D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER)};
    D3D12_SAMPLER_DESC sd={0};sd.Filter=D3D12_FILTER_MIN_MAG_MIP_POINT;sd.AddressU=sd.AddressV=sd.AddressW=D3D12_TEXTURE_ADDRESS_MODE_CLAMP;sd.MaxAnisotropy=1;sd.ComparisonFunc=D3D12_COMPARISON_FUNC_ALWAYS;sd.MaxLOD=1;
    AT(dev,22,CreateSampler)(dev,&sd,s);AT(dev,24,CopySimple)(dev,1,s2,s,D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER);
    if(AT(cpu,2,Release)(cpu)!=0||AT(buffer,2,Release)(buffer)!=3)return 7;
    uint32_t ld[4]={D3D12_COMMAND_LIST_TYPE_COMPUTE,0,1,0};
    if(AT(dev,9,CreateAlloc)(dev,D3D12_COMMAND_LIST_TYPE_COMPUTE,&IID_ID3D12CommandAllocator,&alloc)||AT(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list))return 8;
    void *both[]={gpu,sampler};AT(list,32,BindHeaps)(list,2,both);
    D3D12_GPU_DESCRIPTOR_HANDLE table={AT(gpu,10,GpuHandle)(gpu)+4093*stride};
    AT(list,35,BindTable)(list,0,table);
    if(AT(list,9,NoArg)(list)!=E_NOTIMPL)return 9;
    if(AT(gpu,2,Release)(gpu)!=1||AT(sampler,2,Release)(sampler)!=1)return 10;
    if(AT(alloc,8,NoArg)(alloc)||AT(list,10,ResetList)(list,alloc,NULL))return 11;
    if(AT(list,9,NoArg)(list)||AT(list,2,Release)(list)!=0||AT(alloc,2,Release)(alloc)!=0)return 12;
    puts("V06 DESCRIPTOR METADATA PASS slots=4096 views=3 sampler=1 copied=4 retained=1 table_rejected=1");return 0;
}
int main(void){
    HMODULE module=LoadLibraryA("d3d12_xs_native.dll");if(!module)return 1;
    Factory factory=(Factory)(Slot)GetProcAddress(module,"D3D12XboxCreateDevice");if(!factory)return 2;
    uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};
    void *dev=(void *)1;
    if(factory(NULL,params,&IID_ID3D12Resource,&dev)!=E_NOINTERFACE||dev)return 3;
    if(factory(NULL,params,&IID_ID3D12Device,&dev)||!dev)return 4;
    if(getenv("WORMHOLE_NATIVE_DESCRIPTOR_HEAPS")){int result=descriptor_metadata(dev);if(result){fprintf(stderr,"descriptor metadata failure %d\n",result);return 100+result;}}
    void *identity=NULL;
    if(AT(dev,0,Query)(dev,&IID_IUnknown,&identity)||identity!=dev||AT(identity,2,Release)(identity)!=1)return 5;
    D3D12_HEAP_PROPERTIES heap={0};heap.Type=D3D12_HEAP_TYPE_UPLOAD;heap.CreationNodeMask=heap.VisibleNodeMask=1;
    D3D12_RESOURCE_DESC desc={0};desc.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER;desc.Width=64;desc.Height=1;
    desc.DepthOrArraySize=desc.MipLevels=1;desc.SampleDesc.Count=1;desc.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    void *src=NULL,*dst=NULL,*queue=NULL,*alloc=NULL,*list=NULL,*fence=NULL;
    if(AT(dev,27,CreateRes)(dev,&heap,D3D12_HEAP_FLAG_NONE,&desc,D3D12_RESOURCE_STATE_GENERIC_READ,NULL,&IID_ID3D12Resource,&src))return 6;
    heap.Type=D3D12_HEAP_TYPE_READBACK;
    if(AT(dev,27,CreateRes)(dev,&heap,D3D12_HEAP_FLAG_NONE,&desc,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&dst))return 7;
    D3D12_RESOURCE_DESC got={0};if(AT(src,10,Desc)(src,&got)!=&got||got.Width!=64)return 8;
    if(AT(src,7,Query)(src,&IID_ID3D12Device,&identity)||identity!=dev)return 9;
    AT(identity,2,Release)(identity);
    D3D12_RANGE empty={0,0},full={0,64};uint8_t *mapped=NULL;
    if(AT(src,8,Map)(src,0,&empty,(void **)&mapped)||!mapped)return 10;
    for(unsigned i=0;i<64;i++)mapped[i]=(uint8_t)(i^0x9b);
    AT(src,9,Unmap)(src,0,&full);
    D3D12_COMMAND_QUEUE_DESC q={0};q.Type=D3D12_COMMAND_LIST_TYPE_COPY;
    if(AT(dev,8,CreateQueue)(dev,&q,&IID_ID3D12CommandQueue,&queue))return 11;
    if(AT(dev,9,CreateAlloc)(dev,D3D12_COMMAND_LIST_TYPE_COPY,&IID_ID3D12CommandAllocator,&alloc))return 12;
    uint32_t list_desc[4]={D3D12_COMMAND_LIST_TYPE_COPY,0,1,0};
    if(AT(dev,73,CreateList)(dev,list_desc,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list))return 13;
    if(AT(dev,36,CreateFence)(dev,0,D3D12_FENCE_FLAG_NONE,&IID_ID3D12Fence,&fence))return 14;
    if(AT(list,9,NoArg)(list)||AT(alloc,8,NoArg)(alloc)||AT(list,10,ResetList)(list,alloc,NULL))return 15;
    AT(list,15,Copy)(list,dst,0,src,0,32);
    AT(list,15,Copy)(list,dst,32,src,32,32);
    if(AT(alloc,8,NoArg)(alloc)!=E_FAIL||AT(list,9,NoArg)(list))return 16;
    void *lists[]={list};AT(queue,10,Execute)(queue,1,lists);
    if(AT(queue,14,QueueFence)(queue,fence,0x100000007ull)||AT(fence,8,Completed)(fence)!=0x100000007ull)return 17;
    if(AT(queue,15,QueueFence)(queue,fence,0x100000008ull)!=E_NOTIMPL)return 18;
    HANDLE event=CreateEventW(NULL,FALSE,FALSE,NULL);if(!event)return 19;
    if(AT(fence,9,Event)(fence,0x100000007ull,event)||WaitForSingleObject(event,0)!=WAIT_OBJECT_0)return 20;
    CloseHandle(event);
    if(AT(dst,8,Map)(dst,0,&full,(void **)&mapped)||!mapped)return 21;
    for(unsigned i=0;i<64;i++)if(mapped[i]!=(uint8_t)(i^0x9b))return 22;
    AT(dst,9,Unmap)(dst,0,&empty);
    if(AT(alloc,8,NoArg)(alloc)||AT(list,10,ResetList)(list,alloc,NULL))return 23;
    AT(list,15,Copy)(list,dst,0,src,0,68);
    if(AT(list,9,NoArg)(list)!=E_INVALIDARG)return 24;
    /* Direct queue with persistent native render target and an RTV snapshot.
       Readback is a separate submission after the clear. */
    void *image=NULL,*rb=NULL,*rtvheap=NULL,*direct=NULL,*da=NULL,*dl=NULL;
    heap.Type=D3D12_HEAP_TYPE_DEFAULT;
    D3D12_RESOURCE_DESC im=desc;im.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D;im.Width=3;im.Height=2;
    im.Format=DXGI_FORMAT_R8G8B8A8_UNORM;im.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN;im.Flags=D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    if(AT(dev,27,CreateRes)(dev,&heap,D3D12_HEAP_FLAG_NONE,&im,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,&image))return 26;
    heap.Type=D3D12_HEAP_TYPE_READBACK;desc.Width=512;
    if(AT(dev,27,CreateRes)(dev,&heap,D3D12_HEAP_FLAG_NONE,&desc,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&rb))return 27;
    D3D12_DESCRIPTOR_HEAP_DESC hd={0};hd.Type=D3D12_DESCRIPTOR_HEAP_TYPE_RTV;hd.NumDescriptors=1;
    if(AT(dev,14,CreateHeap)(dev,&hd,&IID_ID3D12DescriptorHeap,&rtvheap))return 28;
    D3D12_CPU_DESCRIPTOR_HANDLE handle={AT(rtvheap,9,CpuHandle)(rtvheap)};
    AT(dev,20,CreateRtv)(dev,image,NULL,handle);
    if(getenv("WORMHOLE_NATIVE_DESCRIPTOR_HEAPS")){
        void *copyheap=NULL;if(AT(dev,14,CreateHeap)(dev,&hd,&IID_ID3D12DescriptorHeap,&copyheap))return 114;
        D3D12_CPU_DESCRIPTOR_HANDLE copy={AT(copyheap,9,CpuHandle)(copyheap)};AT(dev,24,CopySimple)(dev,1,copy,handle,D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
        AT(rtvheap,2,Release)(rtvheap);rtvheap=copyheap;handle=copy;
    }
    q.Type=D3D12_COMMAND_LIST_TYPE_DIRECT;list_desc[0]=D3D12_COMMAND_LIST_TYPE_DIRECT;
    if(AT(dev,8,CreateQueue)(dev,&q,&IID_ID3D12CommandQueue,&direct)||AT(dev,9,CreateAlloc)(dev,q.Type,&IID_ID3D12CommandAllocator,&da)||
       AT(dev,73,CreateList)(dev,list_desc,da,NULL,&IID_ID3D12GraphicsCommandList,&dl))return 29;
    FLOAT color[4]={1,0,1,1};
    AT(dl,52,ClearRtv)(dl,handle,color,0,NULL);
    AT(rtvheap,2,Release)(rtvheap); /* Recorded clear keeps its image. */
    if(AT(dl,9,NoArg)(dl))return 30;
    void *direct_lists[]={dl};AT(direct,10,Execute)(direct,1,direct_lists);
    if(AT(da,8,NoArg)(da)||AT(dl,10,ResetList)(dl,da,NULL))return 31;
    D3D12_RESOURCE_BARRIER barrier={0};barrier.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
    barrier.Transition.pResource=(ID3D12Resource *)image;barrier.Transition.Subresource=D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
    barrier.Transition.StateBefore=D3D12_RESOURCE_STATE_RENDER_TARGET;barrier.Transition.StateAfter=D3D12_RESOURCE_STATE_COPY_SOURCE;
    AT(dl,26,Barrier)(dl,1,&barrier);
    D3D12_TEXTURE_COPY_LOCATION from={0},to={0};from.pResource=(ID3D12Resource *)image;from.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
    to.pResource=(ID3D12Resource *)rb;to.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT;
    to.PlacedFootprint.Footprint=(D3D12_SUBRESOURCE_FOOTPRINT){DXGI_FORMAT_R8G8B8A8_UNORM,3,2,1,256};
    AT(dl,16,TextureCopy)(dl,&to,0,0,0,&from,NULL);
    if(AT(dl,9,NoArg)(dl))return 32;
    AT(direct,10,Execute)(direct,1,direct_lists);
    D3D12_RANGE readback={0,512};
    if(AT(rb,8,Map)(rb,0,&readback,(void **)&mapped)||!mapped)return 33;
    const uint8_t magenta[4]={255,0,255,255};
    for(unsigned row=0;row<2;row++)for(unsigned col=0;col<3;col++)if(memcmp(mapped+row*256+col*4,magenta,4))return 34;
    for(unsigned row=0;row<2;row++)for(unsigned col=12;col<256;col++)if(mapped[row*256+col])return 35;
    AT(rb,9,Unmap)(rb,0,&empty);
    AT(dl,2,Release)(dl);AT(da,2,Release)(da);AT(direct,2,Release)(direct);AT(image,2,Release)(image);AT(rb,2,Release)(rb);
    puts("V06G XBOX RTV PASS pixels=6 persistent_submissions=2");
    if(getenv("WORMHOLE_NATIVE_DESCRIPTOR_HEAPS"))puts("V06 DESCRIPTOR RTV COPY PASS pixels=6");
    /* Upload from a pitched buffer, image-to-image copy and readback on the
       actual Xbox COPY queue. Padding must never be treated as pixels. */
    void *upload=NULL,*first=NULL,*second=NULL,*texture_rb=NULL;
    D3D12_RESOURCE_DESC tex=im;tex.Flags=D3D12_RESOURCE_FLAG_NONE;
    heap.Type=D3D12_HEAP_TYPE_DEFAULT;
    if(AT(dev,27,CreateRes)(dev,&heap,0,&tex,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&first)||
       AT(dev,27,CreateRes)(dev,&heap,0,&tex,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&second))return 81;
    heap.Type=D3D12_HEAP_TYPE_UPLOAD;
    if(AT(dev,27,CreateRes)(dev,&heap,0,&desc,D3D12_RESOURCE_STATE_GENERIC_READ,NULL,&IID_ID3D12Resource,&upload))return 82;
    heap.Type=D3D12_HEAP_TYPE_READBACK;
    if(AT(dev,27,CreateRes)(dev,&heap,0,&desc,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&texture_rb))return 83;
    if(AT(upload,8,Map)(upload,0,&empty,(void **)&mapped)||!mapped)return 84;
    memset(mapped,0xa5,512);for(unsigned yy=0;yy<2;yy++)for(unsigned xx=0;xx<12;xx++)mapped[yy*256+xx]=(uint8_t)(yy*17+xx);
    AT(upload,9,Unmap)(upload,0,&readback);
    if(AT(alloc,8,NoArg)(alloc)||AT(list,10,ResetList)(list,alloc,NULL))return 85;
    D3D12_TEXTURE_COPY_LOCATION u={0},t1={0},t2={0},tr={0};
    u.pResource=(ID3D12Resource *)upload;u.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT;
    u.PlacedFootprint.Footprint=(D3D12_SUBRESOURCE_FOOTPRINT){DXGI_FORMAT_R8G8B8A8_UNORM,3,2,1,256};
    t1.pResource=(ID3D12Resource *)first;t1.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
    t2.pResource=(ID3D12Resource *)second;t2.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
    tr=u;tr.pResource=(ID3D12Resource *)texture_rb;
    AT(list,16,TextureCopy)(list,&t1,0,0,0,&u,NULL);
    barrier.Transition.pResource=(ID3D12Resource *)first;barrier.Transition.StateBefore=D3D12_RESOURCE_STATE_COPY_DEST;barrier.Transition.StateAfter=D3D12_RESOURCE_STATE_COPY_SOURCE;
    AT(list,26,Barrier)(list,1,&barrier);
    AT(list,16,TextureCopy)(list,&t2,0,0,0,&t1,NULL);
    barrier.Transition.pResource=(ID3D12Resource *)second;AT(list,26,Barrier)(list,1,&barrier);
    AT(list,16,TextureCopy)(list,&tr,0,0,0,&t2,NULL);
    if(AT(list,9,NoArg)(list))return 86;
    AT(queue,10,Execute)(queue,1,lists);
    if(AT(texture_rb,8,Map)(texture_rb,0,&readback,(void **)&mapped)||!mapped)return 87;
    for(unsigned yy=0;yy<2;yy++){for(unsigned xx=0;xx<12;xx++)if(mapped[yy*256+xx]!=(uint8_t)(yy*17+xx))return 88;for(unsigned xx=12;xx<256;xx++)if(mapped[yy*256+xx])return 89;}
    AT(texture_rb,9,Unmap)(texture_rb,0,&empty);
    if(AT(alloc,8,NoArg)(alloc)||AT(list,10,ResetList)(list,alloc,NULL)||AT(list,9,NoArg)(list))return 90;
    AT(upload,2,Release)(upload);AT(first,2,Release)(first);AT(second,2,Release)(second);AT(texture_rb,2,Release)(texture_rb);
    puts("V06 TEXTURE TRANSFER PASS pixels=6 upload=1 image_copy=1 readback=1 padding_preserved=1");
    /* Two views in one native device-local buffer allocation. Copy queue
       COMMON promotion/decay, nonzero backing offsets, retention after heap release. */
    D3D12_HEAP_DESC mh={0},got_heap={0};mh.SizeInBytes=131072;mh.Properties.Type=D3D12_HEAP_TYPE_DEFAULT;
    mh.Properties.CreationNodeMask=mh.Properties.VisibleNodeMask=1;mh.Flags=D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS;
    void *memory=NULL,*pa=NULL,*pb=NULL,*bad=(void *)1;
    desc.Width=64;
    if(AT(dev,28,CreateMemoryHeap)(dev,&mh,&IID_ID3D12Heap,&memory)||!memory)return 50;
    if(AT(memory,8,HeapDesc)(memory,&got_heap)!=&got_heap||got_heap.SizeInBytes!=131072)return 51;
    if(AT(dev,29,CreatePlaced)(dev,memory,0,&desc,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&pa))return 52;
    if(AT(dev,29,CreatePlaced)(dev,memory,65536,&desc,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&pb))return 53;
    if(AT(dev,29,CreatePlaced)(dev,memory,0,&desc,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&bad)!=E_INVALIDARG||bad)return 54;
    if(AT(dev,29,CreatePlaced)(dev,memory,4,&desc,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&bad)!=E_INVALIDARG||bad)return 55;
    if(AT(dev,29,CreatePlaced)(dev,memory,131072,&desc,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&bad)!=E_INVALIDARG||bad)return 56;
    if(AT(pa,8,Map)(pa,0,&empty,(void **)&mapped)!=E_INVALIDARG||mapped)return 57;
    AT(memory,2,Release)(memory);
    if(AT(alloc,8,NoArg)(alloc)||AT(list,10,ResetList)(list,alloc,NULL))return 58;
    AT(list,15,Copy)(list,pa,0,src,0,64);
    AT(list,15,Copy)(list,pb,0,pa,0,64);
    AT(list,15,Copy)(list,dst,0,pb,0,64);
    if(AT(list,9,NoArg)(list))return 59;
    AT(pa,2,Release)(pa);AT(pb,2,Release)(pb);
    /* Change readback oracle from the old identical contents by changing source. */
    if(AT(src,8,Map)(src,0,&empty,(void **)&mapped)||!mapped)return 60;
    for(unsigned i=0;i<64;i++)mapped[i]=(uint8_t)(i^0x42);
    AT(src,9,Unmap)(src,0,&full);
    AT(queue,10,Execute)(queue,1,lists);
    if(AT(dst,8,Map)(dst,0,&full,(void **)&mapped)||!mapped)return 61;
    for(unsigned i=0;i<64;i++)if(mapped[i]!=(uint8_t)(i^0x42))return 62;
    AT(dst,9,Unmap)(dst,0,&empty);
    if(AT(alloc,8,NoArg)(alloc)||AT(list,10,ResetList)(list,alloc,NULL)||AT(list,9,NoArg)(list))return 63;
    puts("V06J XBOX HEAP PASS placed=2 bytes=64 overlap_rejected=1 retained=1");
    D3D12_RESOURCE_DESC queries[2]={desc,desc};queries[1].Width=65540;
    D3D12_RESOURCE_ALLOCATION_INFO ai={0};
    if(AT(dev,25,AllocationInfo)(&ai,dev,0,2,queries)!=&ai||ai.SizeInBytes!=196608||ai.Alignment!=65536)return 64;
    queries[1].Width=0;
    if(AT(dev,25,AllocationInfo)(&ai,dev,0,2,queries)!=&ai||ai.SizeInBytes!=UINT64_MAX||ai.Alignment!=0)return 65;
    heap.Type=D3D12_HEAP_TYPE_DEFAULT;
    void *committed=NULL;
    if(AT(dev,27,CreateRes)(dev,&heap,D3D12_HEAP_FLAG_NONE,&desc,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&committed)||!committed)return 66;
    if(AT(alloc,8,NoArg)(alloc)||AT(list,10,ResetList)(list,alloc,NULL))return 67;
    AT(list,15,Copy)(list,committed,0,src,0,64);
    AT(list,15,Copy)(list,dst,0,committed,0,64);
    if(AT(list,9,NoArg)(list))return 68;
    AT(committed,2,Release)(committed);
    if(AT(src,8,Map)(src,0,&empty,(void **)&mapped)||!mapped)return 69;
    for(unsigned i=0;i<64;i++)mapped[i]=(uint8_t)(i^0x73);
    AT(src,9,Unmap)(src,0,&full);AT(queue,10,Execute)(queue,1,lists);
    if(AT(dst,8,Map)(dst,0,&full,(void **)&mapped)||!mapped)return 70;
    for(unsigned i=0;i<64;i++)if(mapped[i]!=(uint8_t)(i^0x73))return 71;
    AT(dst,9,Unmap)(dst,0,&empty);
    if(AT(alloc,8,NoArg)(alloc)||AT(list,10,ResetList)(list,alloc,NULL)||AT(list,9,NoArg)(list))return 72;
    puts("V06K XBOX COMMITTED PASS bytes=64 allocation_info=196608 invalid_rejected=1");
    if(getenv("WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB")){
        // Exercise the real PE map/unmap and GPU copy over two wire chunks.
        const SIZE_T n=20u*1024u*1024u;
        void *large_src=NULL,*large_dst=NULL;
        desc.Width=n;heap.Type=D3D12_HEAP_TYPE_UPLOAD;
        if(AT(dev,27,CreateRes)(dev,&heap,0,&desc,D3D12_RESOURCE_STATE_GENERIC_READ,NULL,&IID_ID3D12Resource,&large_src))return 73;
        heap.Type=D3D12_HEAP_TYPE_READBACK;
        if(AT(dev,27,CreateRes)(dev,&heap,0,&desc,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&large_dst))return 74;
        D3D12_RANGE large={0,n};
        if(AT(large_src,8,Map)(large_src,0,&empty,(void **)&mapped)||!mapped)return 75;
        for(SIZE_T i=0;i<n;i++)mapped[i]=(uint8_t)(i^(i>>12)^(i>>20));
        AT(large_src,9,Unmap)(large_src,0,&large);
        if(AT(alloc,8,NoArg)(alloc)||AT(list,10,ResetList)(list,alloc,NULL))return 76;
        AT(list,15,Copy)(list,large_dst,0,large_src,0,n);
        if(AT(list,9,NoArg)(list))return 77;
        AT(queue,10,Execute)(queue,1,lists);
        if(AT(large_dst,8,Map)(large_dst,0,&large,(void **)&mapped)||!mapped)return 78;
        for(SIZE_T i=0;i<n;i++)if(mapped[i]!=(uint8_t)(i^(i>>12)^(i>>20)))return 79;
        AT(large_dst,9,Unmap)(large_dst,0,&empty);
        if(AT(alloc,8,NoArg)(alloc)||AT(list,10,ResetList)(list,alloc,NULL)||AT(list,9,NoArg)(list))return 80;
        AT(large_src,2,Release)(large_src);AT(large_dst,2,Release)(large_dst);
        puts("V06 RUNTIME PE CAPACITY PASS bytes=20971520 upload_chunks=2 readback_chunks=2");
    }
    if(getenv("WORMHOLE_NATIVE_TEST_COMMAND_STORAGE")){
        void *extra_alloc=NULL,*extra_list=NULL;
        uint32_t extra_desc[4]={D3D12_COMMAND_LIST_TYPE_COPY,0,1,0};
        if(AT(dev,9,CreateAlloc)(dev,D3D12_COMMAND_LIST_TYPE_COPY,&IID_ID3D12CommandAllocator,&extra_alloc)||
           AT(dev,73,CreateList)(dev,extra_desc,extra_alloc,NULL,&IID_ID3D12GraphicsCommandList,&extra_list))return 100;
        if(AT(alloc,8,NoArg)(alloc)||AT(list,10,ResetList)(list,alloc,NULL))return 101;
        for(unsigned i=0;i<64;i++)AT(list,15,Copy)(list,dst,(i%16)*4,src,(i%16)*4,4);
        if(AT(list,9,NoArg)(list))return 102;
        AT(extra_list,15,Copy)(extra_list,dst,60,src,0,4);
        if(AT(extra_list,9,NoArg)(extra_list))return 103;
        for(unsigned pass=0;pass<2;pass++){
            if(AT(src,8,Map)(src,0,&empty,(void **)&mapped)||!mapped)return 104;
            for(unsigned i=0;i<64;i++)mapped[i]=(uint8_t)(i^(pass?0x31:0x9b));
            AT(src,9,Unmap)(src,0,&full);
            void *batch[]={list,extra_list};AT(queue,10,Execute)(queue,pass?2:1,batch);
            if(AT(dst,8,Map)(dst,0,&full,(void **)&mapped)||!mapped)return 105;
            for(unsigned i=0;i<64;i++){
                unsigned from=pass&&i>=60?i-60:i;
                if(mapped[i]!=(uint8_t)(from^(pass?0x31:0x9b)))return 106;
            }
            AT(dst,9,Unmap)(dst,0,&empty);
        }
        AT(extra_list,2,Release)(extra_list);AT(extra_alloc,2,Release)(extra_alloc);
        if(AT(alloc,8,NoArg)(alloc)||AT(list,10,ResetList)(list,alloc,NULL)||AT(list,9,NoArg)(list))return 107;
        puts("V06 COPY PACKET PASS stack_records=64 heap_records=65 bytes=128");
    }
    /* Children retain the device, and a recorded list retains resources. */
    if(AT(dev,2,Release)(dev)!=6)return 25;
    AT(src,2,Release)(src);AT(dst,2,Release)(dst);
    AT(list,2,Release)(list);AT(alloc,2,Release)(alloc);AT(queue,2,Release)(queue);AT(fence,2,Release)(fence);
    FreeLibrary(module);
    puts("V06D XBOX ABI PASS factory=1 copy_bytes=64 fence64=1 rejected_copy=1");
    return 0;
}
