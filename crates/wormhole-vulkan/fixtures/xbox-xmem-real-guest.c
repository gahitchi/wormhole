/* SPDX-License-Identifier: GPL-3.0-only */
/* Actual XMem provider + native Vulkan, synthetic data only. */
#include <windows.h>
#include <initguid.h>
#include <d3d12.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
typedef void (WINAPI *Slot)(void);
#define AT(o,n,T) ((T)((*(Slot **)(o))[n]))
#define CHECK(x) do{if(!(x)){fprintf(stderr,"V02J failed line=%d win32=%lu\n",__LINE__,(unsigned long)GetLastError());return 1;}}while(0)
typedef BOOL (WINAPI *Allocate)(uint64_t,SIZE_T *,uint64_t *);
typedef void *(WINAPI *MapPages)(void *,SIZE_T,const uint64_t *);
typedef BOOL (WINAPI *FreePages)(SIZE_T,const uint64_t *);
typedef void *(WINAPI *Reserve)(void *,SIZE_T,uint32_t,uint64_t,uint32_t);
typedef HRESULT (WINAPI *Factory)(void *,const void *,const GUID *,void **);
typedef ULONG (WINAPI *Release)(void *);
typedef HRESULT (WINAPI *Register)(void *,uint64_t,UINT,SIZE_T *);
typedef void (WINAPI *Unregister)(void *,SIZE_T);
typedef HRESULT (WINAPI *VirtualPlace)(void *,uint64_t,const D3D12_RESOURCE_DESC *,D3D12_RESOURCE_STATES,const D3D12_CLEAR_VALUE *,const GUID *,void **);
typedef HRESULT (WINAPI *CreateRes)(void *,const D3D12_HEAP_PROPERTIES *,D3D12_HEAP_FLAGS,const D3D12_RESOURCE_DESC *,D3D12_RESOURCE_STATES,const D3D12_CLEAR_VALUE *,const GUID *,void **);
typedef HRESULT (WINAPI *CreateQueue)(void *,const D3D12_COMMAND_QUEUE_DESC *,const GUID *,void **);
typedef HRESULT (WINAPI *CreateAlloc)(void *,D3D12_COMMAND_LIST_TYPE,const GUID *,void **);
typedef HRESULT (WINAPI *CreateList)(void *,const uint32_t *,void *,void *,const GUID *,void **);
typedef HRESULT (WINAPI *Map)(void *,UINT,const D3D12_RANGE *,void **);
typedef void (WINAPI *Unmap)(void *,UINT,const D3D12_RANGE *);
typedef HRESULT (WINAPI *NoArg)(void *);
typedef HRESULT (WINAPI *ResetList)(void *,void *,void *);
typedef void (WINAPI *Copy)(void *,void *,uint64_t,void *,uint64_t,uint64_t);
typedef void (WINAPI *Execute)(void *,UINT,void *const *);
typedef uint64_t (WINAPI *Watch)(uint64_t,uint64_t,const volatile LONG **);
typedef uint32_t (WINAPI *Rearm)(uint64_t);
typedef void (WINAPI *Unwatch)(uint64_t);
#define PAGE_BYTES 65536u
int main(void){
    HMODULE xm=LoadLibraryW(L"xmem.dll");CHECK(xm);
    Allocate allocate=(Allocate)(Slot)GetProcAddress(xm,"XMemAllocatePhysicalPages");
    MapPages map_pages=(MapPages)(Slot)GetProcAddress(xm,"XMemMapPhysicalPages");
    FreePages free_pages=(FreePages)(Slot)GetProcAddress(xm,"XMemFreePhysicalPages");
    Reserve reserve=(Reserve)(Slot)GetProcAddress(xm,"XMemVirtualAlloc");
    Watch watch=(Watch)(Slot)GetProcAddress(xm,"TuxBoxWatchPhysicalRange");
    Rearm rearm=(Rearm)(Slot)GetProcAddress(xm,"TuxBoxRearmPhysicalWatch");
    Unwatch unwatch=(Unwatch)(Slot)GetProcAddress(xm,"TuxBoxUnwatchPhysicalRange");
    CHECK(allocate&&map_pages&&free_pages&&reserve&&watch&&rearm&&unwatch);
    CHECK(!GetProcAddress(xm,"fixture_configure"));
    uint64_t tokens[3]={0};SIZE_T count=3;CHECK(allocate(0x20400000,&count,tokens)&&count==3);
    uint8_t *mem=reserve(NULL,3*PAGE_BYTES,0x20402000,0x23,0x2404);CHECK(mem);
    CHECK(map_pages(mem,2,tokens)==mem);
    uint8_t *data=mem+PAGE_BYTES-32;
    printf("V02J ACTUAL XMEM MAP PASS pages=2 reserved=3\n");
    HMODULE m=LoadLibraryA("d3d12_xs_native.dll");CHECK(m);
    Factory factory=(Factory)(Slot)GetProcAddress(m,"D3D12XboxCreateDevice");CHECK(factory);
    uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};void *dev=NULL;
    CHECK(!factory(NULL,params,&IID_ID3D12Device,&dev));
    SIZE_T pool=0,bad=123;
    CHECK(!AT(dev,74,Register)(dev,(uint64_t)(uintptr_t)mem,2,&pool)&&pool);
    CHECK(FAILED(AT(dev,74,Register)(dev,(uint64_t)(uintptr_t)(mem+2*PAGE_BYTES),1,&bad))&&!bad);
    D3D12_RESOURCE_DESC desc={0};desc.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER;desc.Width=64;desc.Height=1;desc.DepthOrArraySize=desc.MipLevels=1;desc.SampleDesc.Count=1;desc.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    void *src=NULL,*wr=NULL,*dst=NULL,*upload=NULL,*queue=NULL,*alloc=NULL,*list=NULL;
    CHECK(!AT(dev,44,VirtualPlace)(dev,(uint64_t)(uintptr_t)data,&desc,D3D12_RESOURCE_STATE_GENERIC_READ,NULL,&IID_ID3D12Resource,&src));
    CHECK(!AT(dev,44,VirtualPlace)(dev,(uint64_t)(uintptr_t)data,&desc,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&wr));
    D3D12_HEAP_PROPERTIES heap={0};heap.Type=D3D12_HEAP_TYPE_READBACK;heap.CreationNodeMask=heap.VisibleNodeMask=1;
    CHECK(!AT(dev,27,CreateRes)(dev,&heap,0,&desc,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&dst));
    heap.Type=D3D12_HEAP_TYPE_UPLOAD;
    CHECK(!AT(dev,27,CreateRes)(dev,&heap,0,&desc,D3D12_RESOURCE_STATE_GENERIC_READ,NULL,&IID_ID3D12Resource,&upload));
    D3D12_COMMAND_QUEUE_DESC q={0};q.Type=D3D12_COMMAND_LIST_TYPE_COPY;uint32_t ld[4]={D3D12_COMMAND_LIST_TYPE_COPY,0,1,0};
    CHECK(!AT(dev,8,CreateQueue)(dev,&q,&IID_ID3D12CommandQueue,&queue)&&!AT(dev,9,CreateAlloc)(dev,q.Type,&IID_ID3D12CommandAllocator,&alloc)&&!AT(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list));
    AT(list,15,Copy)(list,dst,0,src,0,64);CHECK(!AT(list,9,NoArg)(list));
    void *lists[]={list};D3D12_RANGE full={0,64},empty={0,0};uint8_t *mapped=NULL;
    for(unsigned pass=0;pass<2;pass++){
        for(unsigned i=0;i<64;i++)data[i]=(uint8_t)(i^pass^0x51);
        AT(queue,10,Execute)(queue,1,lists);
        CHECK(!AT(dst,8,Map)(dst,0,&full,(void **)&mapped));
        for(unsigned i=0;i<64;i++)CHECK(mapped[i]==(uint8_t)(i^pass^0x51));
        AT(dst,9,Unmap)(dst,0,&empty);
    }
    puts("V02J ACTUAL XMEM READ PASS snapshots=2 bytes=128");
    CHECK(!AT(upload,8,Map)(upload,0,&empty,(void **)&mapped));
    for(unsigned i=0;i<64;i++)mapped[i]=(uint8_t)(i^0xa6);
    AT(upload,9,Unmap)(upload,0,&full);
    data[-1]=0x9b;data[64]=0x6c;
    const volatile LONG *cell=NULL;uint64_t wid=watch((uint64_t)(uintptr_t)data,64,&cell);
    uint32_t watch_status=UINT32_MAX;
    if(wid&&cell)watch_status=rearm(wid);
    CHECK(!AT(alloc,8,NoArg)(alloc)&&!AT(list,10,ResetList)(list,alloc,NULL));
    AT(list,15,Copy)(list,wr,0,upload,0,64);
    AT(list,15,Copy)(list,dst,0,src,0,64);
    CHECK(!AT(list,9,NoArg)(list));AT(queue,10,Execute)(queue,1,lists);
    CHECK(!AT(dst,8,Map)(dst,0,&full,(void **)&mapped));
    for(unsigned i=0;i<64;i++)CHECK(mapped[i]==(uint8_t)(i^0xa6)&&data[i]==(uint8_t)(i^0xa6));
    CHECK(data[-1]==0x9b&&data[64]==0x6c);
    AT(dst,9,Unmap)(dst,0,&empty);
    LONG marks=wid&&cell?InterlockedCompareExchange((volatile LONG *)cell,0,0):0;
    if(wid)unwatch(wid);
    printf("V02J ACTUAL XMEM WATCH available=%u rearm=%u marks=%ld\n",wid&&cell?1u:0u,(unsigned)watch_status,(long)marks);
    // Write tracking availability differs by real provider/configuration.
    // Only the dense byte and lifetime behavior is a mandatory gate here.
    CHECK(!AT(alloc,8,NoArg)(alloc)&&!AT(list,10,ResetList)(list,alloc,NULL));
    AT(dev,75,Unregister)(dev,pool);
    AT(list,15,Copy)(list,dst,0,src,0,64);CHECK(AT(list,9,NoArg)(list)==E_INVALIDARG);
    AT(src,2,Release)(src);AT(wr,2,Release)(wr);AT(dst,2,Release)(dst);AT(upload,2,Release)(upload);
    AT(list,2,Release)(list);AT(alloc,2,Release)(alloc);AT(queue,2,Release)(queue);CHECK(AT(dev,2,Release)(dev)==0);
    CHECK(map_pages(mem,2,NULL)==mem);CHECK(free_pages(3,tokens));CHECK(VirtualFree(mem,0,MEM_RELEASE));
    FreeLibrary(m);FreeLibrary(xm);
    puts("V02J ACTUAL XMEM PASS read=128 write=64 alias=64 guards=2 hole_rejected=1 retired=1 cleanup=1");
    return 0;
}
