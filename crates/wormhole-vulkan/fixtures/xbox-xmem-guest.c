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

typedef HRESULT (WINAPI *Register)(void *,uint64_t,UINT,SIZE_T *);
typedef void (WINAPI *Unregister)(void *,SIZE_T);
typedef HRESULT (WINAPI *VirtualPlace)(void *,uint64_t,const D3D12_RESOURCE_DESC *,D3D12_RESOURCE_STATES,const D3D12_CLEAR_VALUE *,const GUID *,void **);
typedef void (WINAPI *Configure)(unsigned);
typedef void *(WINAPI *Pages)(void);
typedef unsigned (WINAPI *Counter)(void);
typedef void (WINAPI *Notify)(void);
#define CHECK(x) do{if(!(x)){fprintf(stderr,"failed at line %d\n",__LINE__);return 1;}}while(0)
int main(void){
    HMODULE xm=LoadLibraryW(L"xmem.dll");CHECK(xm);
    Configure configure=(Configure)(Slot)GetProcAddress(xm,"fixture_configure");
    Pages pages=(Pages)(Slot)GetProcAddress(xm,"fixture_pages");
    Counter acquired=(Counter)(Slot)GetProcAddress(xm,"fixture_acquired"),released=(Counter)(Slot)GetProcAddress(xm,"fixture_released");
    Notify invalidate=(Notify)(Slot)GetProcAddress(xm,"fixture_invalidate"),free_pages=(Notify)(Slot)GetProcAddress(xm,"fixture_free_pages");
    Notify disjoint=(Notify)(Slot)GetProcAddress(xm,"fixture_invalidate_disjoint");
    CHECK(configure&&pages&&acquired&&released&&invalidate&&free_pages&&disjoint);
    const char *flag=getenv("WORMHOLE_NATIVE_XMEM_WRITEBACK");int writeback=flag&&strcmp(flag,"1")==0;
    const char *access_flag=getenv("WORMHOLE_NATIVE_XMEM_ACCESS");int access=access_flag&&strcmp(access_flag,"1")==0;
    Counter accesses=(Counter)(Slot)GetProcAddress(xm,"fixture_access_attempts"),notes=(Counter)(Slot)GetProcAddress(xm,"fixture_notes"),
        note_bytes=(Counter)(Slot)GetProcAddress(xm,"fixture_note_bytes"),note_invalid=(Counter)(Slot)GetProcAddress(xm,"fixture_note_invalid");
    CHECK(!access||(accesses&&notes&&note_bytes&&note_invalid));
    uint8_t *mem=pages();CHECK(mem);configure(writeback?7:6);
    HMODULE m=LoadLibraryA("d3d12_xs_native.dll");CHECK(m);
    Factory factory=(Factory)(Slot)GetProcAddress(m,"D3D12XboxCreateDevice");CHECK(factory);
    uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};void *dev=NULL;
    CHECK(!factory(NULL,params,&IID_ID3D12Device,&dev));
    SIZE_T pool=0,bad_pool=123;CHECK(!AT(dev,74,Register)(dev,0x10000,2,&pool)&&pool);
    CHECK(AT(dev,74,Register)(dev,0x10000,1,&bad_pool)==E_INVALIDARG&&!bad_pool);
    D3D12_RESOURCE_DESC desc={0};desc.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER;desc.Width=64;desc.Height=1;desc.DepthOrArraySize=desc.MipLevels=1;desc.SampleDesc.Count=1;desc.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    void *src=NULL,*dst=NULL,*queue=NULL,*alloc=NULL,*list=NULL;
    CHECK(!AT(dev,44,VirtualPlace)(dev,0x1ffe0,&desc,D3D12_RESOURCE_STATE_GENERIC_READ,NULL,&IID_ID3D12Resource,&src));
    CHECK(acquired()==2&&released()==(access?2u:1u));
    D3D12_HEAP_PROPERTIES heap={0};heap.Type=D3D12_HEAP_TYPE_READBACK;heap.CreationNodeMask=heap.VisibleNodeMask=1;
    CHECK(!AT(dev,27,CreateRes)(dev,&heap,0,&desc,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&dst));
    D3D12_COMMAND_QUEUE_DESC q={0};q.Type=D3D12_COMMAND_LIST_TYPE_COPY;uint32_t ld[4]={D3D12_COMMAND_LIST_TYPE_COPY,0,1,0};
    CHECK(!AT(dev,8,CreateQueue)(dev,&q,&IID_ID3D12CommandQueue,&queue)&&!AT(dev,9,CreateAlloc)(dev,q.Type,&IID_ID3D12CommandAllocator,&alloc)&&!AT(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list));
    AT(list,15,Copy)(list,dst,0,src,0,64);CHECK(!AT(list,9,NoArg)(list));
    void *lists[]={list};D3D12_RANGE full={0,64},empty={0,0};uint8_t *mapped=NULL;
    disjoint(); // Adjacent page notification must not retire the recorded resource.
    for(unsigned pass=0;pass<2;pass++){
        for(unsigned i=0;i<32;i++){mem[65536-32+i]=(uint8_t)(i^pass^0x51);mem[2*65536+i]=(uint8_t)((i+32)^pass^0x51);}
        AT(queue,10,Execute)(queue,1,lists);
        CHECK(!AT(dst,8,Map)(dst,0,&full,(void **)&mapped));
        for(unsigned i=0;i<64;i++)CHECK(mapped[i]==(uint8_t)(i^pass^0x51));
        AT(dst,9,Unmap)(dst,0,&empty);
        if(access)CHECK(acquired()==released());
    }
    if(writeback){
        void *w=NULL,*upload=NULL;
        CHECK(!AT(dev,44,VirtualPlace)(dev,0x1ffe0,&desc,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&w));
        heap.Type=D3D12_HEAP_TYPE_UPLOAD;
        CHECK(!AT(dev,27,CreateRes)(dev,&heap,0,&desc,D3D12_RESOURCE_STATE_GENERIC_READ,NULL,&IID_ID3D12Resource,&upload));
        CHECK(!AT(upload,8,Map)(upload,0,&empty,(void **)&mapped));
        for(unsigned i=0;i<64;i++)mapped[i]=(uint8_t)(i^0xa6);
        AT(upload,9,Unmap)(upload,0,&full);
        mem[65536-33]=0x9b;mem[2*65536+32]=0x6c;
        CHECK(!AT(alloc,8,NoArg)(alloc)&&!AT(list,10,ResetList)(list,alloc,NULL));
        AT(list,15,Copy)(list,w,0,upload,0,64);
        AT(list,15,Copy)(list,dst,0,src,0,64);
        CHECK(!AT(list,9,NoArg)(list));AT(queue,10,Execute)(queue,1,lists);
        CHECK(!AT(dst,8,Map)(dst,0,&full,(void **)&mapped));
        for(unsigned i=0;i<64;i++){
            CHECK(mapped[i]==(uint8_t)(i^0xa6));
            CHECK(mem[i<32?65536-32+i:2*65536+i-32]==(uint8_t)(i^0xa6));
        }
        CHECK(mem[65536-33]==0x9b&&mem[2*65536+32]==0x6c);
        AT(dst,9,Unmap)(dst,0,&empty);
        AT(w,2,Release)(w);AT(upload,2,Release)(upload);
        if(access)CHECK(notes()==2&&note_bytes()==64&&note_invalid()==0&&acquired()==released());
        puts("V06 XMEM WRITEBACK PASS alias_readback=64 cpu_bytes=64 guards=2 ordered=1");
    }
    CHECK(!AT(alloc,8,NoArg)(alloc)&&!AT(list,10,ResetList)(list,alloc,NULL));
    invalidate();AT(list,15,Copy)(list,dst,0,src,0,64);CHECK(AT(list,9,NoArg)(list)==E_INVALIDARG);
    puts("V02I SELECTIVE PASS disjoint=1 affected_rejected=1");
    AT(dev,75,Unregister)(dev,pool);void *bad=(void *)1;
    CHECK(AT(dev,44,VirtualPlace)(dev,0x1ffe0,&desc,D3D12_RESOURCE_STATE_GENERIC_READ,NULL,&IID_ID3D12Resource,&bad)==E_INVALIDARG&&!bad);
    AT(src,2,Release)(src);AT(dst,2,Release)(dst);AT(list,2,Release)(list);AT(alloc,2,Release)(alloc);AT(queue,2,Release)(queue);CHECK(AT(dev,2,Release)(dev)==0);
    CHECK(acquired()==released()&&released()==(access?(writeback?8u:4u):(writeback?3u:2u)));
    if(access){CHECK(accesses()==released());puts(writeback?"V02H XMEM ACCESS PASS leases=8 writes=2 bytes=64 balanced=1":"V02H XMEM READ PASS leases=4 balanced=1");}
    else if(writeback)puts("V06 XMEM HOLDS PASS released=3");else puts("V06NO XMEM SOURCE PASS scattered=2 snapshots=2 bytes=128 retired=1 holds_released=2");
    free_pages();FreeLibrary(m);FreeLibrary(xm);return 0;
}
