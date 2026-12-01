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
int main(void){
    HMODULE module=LoadLibraryA("d3d12_xs_native.dll");if(!module)return 1;
    Factory factory=(Factory)(Slot)GetProcAddress(module,"D3D12XboxCreateDevice");if(!factory)return 2;
    uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};
    void *dev=(void *)1;
    if(factory(NULL,params,&IID_ID3D12Resource,&dev)!=E_NOINTERFACE||dev)return 3;
    if(factory(NULL,params,&IID_ID3D12Device,&dev)||!dev)return 4;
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
    /* Children retain the device, and a recorded list retains resources. */
    if(AT(dev,2,Release)(dev)!=6)return 25;
    AT(src,2,Release)(src);AT(dst,2,Release)(dst);
    AT(list,2,Release)(list);AT(alloc,2,Release)(alloc);AT(queue,2,Release)(queue);AT(fence,2,Release)(fence);
    FreeLibrary(module);
    puts("V06D XBOX ABI PASS factory=1 copy_bytes=64 fence64=1 rejected_copy=1");
    return 0;
}
