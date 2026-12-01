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

#define CHECK(x) do{if(!(x)){fprintf(stderr,"failed at line %d\n",__LINE__);return 1;}}while(0)
int main(void){
    SetEnvironmentVariableA("WORMHOLE_NATIVE_ASYNC_COPY","1");
    /* The provider reads the C runtime environment, inherited from launcher. */
    HMODULE m=LoadLibraryA("d3d12_xs_native.dll");CHECK(m);
    Factory factory=(Factory)(Slot)GetProcAddress(m,"D3D12XboxCreateDevice");CHECK(factory);
    uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};void *dev=NULL;
    CHECK(!factory(NULL,params,&IID_ID3D12Device,&dev));
    D3D12_RESOURCE_DESC desc={0};desc.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER;desc.Width=1048576;desc.Height=1;desc.DepthOrArraySize=desc.MipLevels=1;desc.SampleDesc.Count=1;desc.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    D3D12_HEAP_PROPERTIES heap={0};heap.Type=D3D12_HEAP_TYPE_UPLOAD;heap.CreationNodeMask=heap.VisibleNodeMask=1;
    void *src=NULL,*dst=NULL,*queue=NULL,*alloc=NULL,*list=NULL,*fence=NULL;
    CHECK(!AT(dev,27,CreateRes)(dev,&heap,0,&desc,D3D12_RESOURCE_STATE_GENERIC_READ,NULL,&IID_ID3D12Resource,&src));
    heap.Type=D3D12_HEAP_TYPE_READBACK;CHECK(!AT(dev,27,CreateRes)(dev,&heap,0,&desc,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&dst));
    D3D12_RANGE full={0,1048576},empty={0,0};uint8_t *mapped=NULL;
    CHECK(!AT(src,8,Map)(src,0,&empty,(void **)&mapped));for(unsigned i=0;i<1048576;i++)mapped[i]=(uint8_t)(i^(i>>8));AT(src,9,Unmap)(src,0,&full);
    D3D12_COMMAND_QUEUE_DESC q={0};q.Type=D3D12_COMMAND_LIST_TYPE_COPY;uint32_t ld[4]={D3D12_COMMAND_LIST_TYPE_COPY,0,1,0};
    CHECK(!AT(dev,8,CreateQueue)(dev,&q,&IID_ID3D12CommandQueue,&queue)&&!AT(dev,9,CreateAlloc)(dev,q.Type,&IID_ID3D12CommandAllocator,&alloc)&&!AT(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list));
    CHECK(!AT(dev,36,CreateFence)(dev,0,0,&IID_ID3D12Fence,&fence));
    AT(list,15,Copy)(list,dst,0,src,0,1048576);CHECK(!AT(list,9,NoArg)(list));
    void *lists[]={list};AT(queue,10,Execute)(queue,1,lists);
    CHECK(!AT(queue,14,QueueFence)(queue,fence,0x100000001ull));
    uint64_t before=AT(fence,8,Completed)(fence);CHECK(before==0||before==0x100000001ull);
    CHECK(!AT(queue,15,QueueFence)(queue,fence,0x100000001ull));
    CHECK(AT(fence,8,Completed)(fence)==0x100000001ull);
    /* Release the source and list before host readback. Native resource
       operations drain pending work before destruction. */
    AT(src,2,Release)(src);AT(list,2,Release)(list);AT(alloc,2,Release)(alloc);
    CHECK(!AT(dst,8,Map)(dst,0,&full,(void **)&mapped));for(unsigned i=0;i<1048576;i++)CHECK(mapped[i]==(uint8_t)(i^(i>>8)));AT(dst,9,Unmap)(dst,0,&empty);
    AT(dst,2,Release)(dst);AT(queue,2,Release)(queue);AT(fence,2,Release)(fence);CHECK(AT(dev,2,Release)(dev)==0);FreeLibrary(m);
    puts("V06R XBOX ASYNC PASS bytes=1048576 fence64=1");return 0;
}
