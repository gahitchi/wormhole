/* SPDX-License-Identifier: GPL-3.0-only */
/* Combined V02 pageable transfer buffers and placed optimal images. */
#include <windows.h>
#include <initguid.h>
#include <d3d12.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
typedef void (WINAPI *Slot)(void);
#define AT(o,n,T) ((T)((*(Slot **)(o))[n]))
#define CHECK(x) do{if(!(x)){fprintf(stderr,"V02 MEMORY guest failure line=%d\n",__LINE__);return 1;}}while(0)
typedef HRESULT (WINAPI *Factory)(void *,const void *,const GUID *,void **);
typedef ULONG (WINAPI *Release)(void *);
typedef HRESULT (WINAPI *Pageables)(void *,UINT,void *const *);
typedef D3D12_RESOURCE_ALLOCATION_INFO *(WINAPI *AllocInfo)(D3D12_RESOURCE_ALLOCATION_INFO *,void *,UINT,UINT,const D3D12_RESOURCE_DESC *);
typedef HRESULT (WINAPI *CreateMemoryHeap)(void *,const D3D12_HEAP_DESC *,const GUID *,void **);
typedef HRESULT (WINAPI *CreatePlaced)(void *,void *,uint64_t,const D3D12_RESOURCE_DESC *,D3D12_RESOURCE_STATES,const D3D12_CLEAR_VALUE *,const GUID *,void **);
typedef HRESULT (WINAPI *CreateRes)(void *,const D3D12_HEAP_PROPERTIES *,D3D12_HEAP_FLAGS,const D3D12_RESOURCE_DESC *,D3D12_RESOURCE_STATES,const D3D12_CLEAR_VALUE *,const GUID *,void **);
typedef HRESULT (WINAPI *CreateQueue)(void *,const D3D12_COMMAND_QUEUE_DESC *,const GUID *,void **);
typedef HRESULT (WINAPI *CreateAlloc)(void *,D3D12_COMMAND_LIST_TYPE,const GUID *,void **);
typedef HRESULT (WINAPI *CreateList)(void *,const uint32_t *,void *,void *,const GUID *,void **);
typedef HRESULT (WINAPI *Map)(void *,UINT,const D3D12_RANGE *,void **);
typedef void (WINAPI *Unmap)(void *,UINT,const D3D12_RANGE *);
typedef HRESULT (WINAPI *NoArg)(void *);
typedef HRESULT (WINAPI *ResetList)(void *,void *,void *);
typedef void (WINAPI *Copy)(void *,void *,uint64_t,void *,uint64_t,uint64_t);
typedef void (WINAPI *TextureCopy)(void *,const D3D12_TEXTURE_COPY_LOCATION *,UINT,UINT,UINT,const D3D12_TEXTURE_COPY_LOCATION *,const D3D12_BOX *);
typedef void (WINAPI *Barrier)(void *,UINT,const D3D12_RESOURCE_BARRIER *);
typedef void (WINAPI *Execute)(void *,UINT,void *const *);
int main(void){
    HMODULE m=LoadLibraryA("d3d12_xs_native.dll");CHECK(m);
    Factory factory=(Factory)(Slot)GetProcAddress(m,"D3D12XboxCreateDevice");CHECK(factory);
    uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};void *dev=NULL;
    CHECK(!factory(NULL,params,&IID_ID3D12Device,&dev));
    D3D12_RESOURCE_DESC desc={0};desc.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER;desc.Width=512;desc.Height=1;desc.DepthOrArraySize=desc.MipLevels=1;desc.SampleDesc.Count=1;desc.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    D3D12_HEAP_PROPERTIES props={0};props.Type=D3D12_HEAP_TYPE_UPLOAD;props.CreationNodeMask=props.VisibleNodeMask=1;
    void *upload=NULL,*dst=NULL,*queue=NULL,*alloc=NULL,*list=NULL;
    CHECK(!AT(dev,27,CreateRes)(dev,&props,0,&desc,D3D12_RESOURCE_STATE_GENERIC_READ,NULL,&IID_ID3D12Resource,&upload));
    props.Type=D3D12_HEAP_TYPE_READBACK;CHECK(!AT(dev,27,CreateRes)(dev,&props,0,&desc,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&dst));
    D3D12_COMMAND_QUEUE_DESC q={0};q.Type=D3D12_COMMAND_LIST_TYPE_COPY;uint32_t ld[4]={D3D12_COMMAND_LIST_TYPE_COPY,0,1,0};
    CHECK(!AT(dev,8,CreateQueue)(dev,&q,&IID_ID3D12CommandQueue,&queue)&&!AT(dev,9,CreateAlloc)(dev,q.Type,&IID_ID3D12CommandAllocator,&alloc)&&!AT(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list));
    D3D12_RANGE empty={0,0},full={0,512};uint8_t *mapped=NULL;void *lists[]={list},*both[]={upload,dst},*one[]={upload},*duplicate[]={upload,upload},*foreign[]={upload,queue};
    CHECK(!AT(dev,34,Pageables)(dev,0,NULL)&&!AT(dev,35,Pageables)(dev,0,NULL));
    CHECK(!AT(upload,8,Map)(upload,0,&empty,(void **)&mapped));memset(mapped,0xa5,512);
    for(unsigned y=0;y<2;y++)for(unsigned x=0;x<12;x++)mapped[y*256+x]=(uint8_t)(y*17+x);
    CHECK(AT(dev,35,Pageables)(dev,1,one)==E_INVALIDARG);
    AT(upload,9,Unmap)(upload,0,&full);
    CHECK(AT(dev,35,Pageables)(dev,2,duplicate)==E_INVALIDARG&&AT(dev,35,Pageables)(dev,2,foreign)==E_INVALIDARG);
    CHECK(!AT(dev,34,Pageables)(dev,1,one)&&!AT(dev,35,Pageables)(dev,1,one));
    CHECK(!AT(upload,8,Map)(upload,0,&full,(void **)&mapped)&&mapped[12]==0xa5);AT(upload,9,Unmap)(upload,0,&empty);
    CHECK(!AT(dev,35,Pageables)(dev,2,both));
    CHECK(AT(upload,8,Map)(upload,0,&empty,(void **)&mapped)==E_INVALIDARG&&!mapped);
    CHECK(AT(dev,35,Pageables)(dev,1,one)==E_INVALIDARG);
    AT(list,15,Copy)(list,dst,0,upload,0,64);CHECK(AT(list,9,NoArg)(list)==E_INVALIDARG);
    CHECK(!AT(dev,34,Pageables)(dev,2,both));
    CHECK(!AT(alloc,8,NoArg)(alloc)&&!AT(list,10,ResetList)(list,alloc,NULL));
    AT(list,15,Copy)(list,dst,0,upload,0,512);CHECK(!AT(list,9,NoArg)(list));AT(queue,10,Execute)(queue,1,lists);
    CHECK(!AT(dst,8,Map)(dst,0,&full,(void **)&mapped));
    for(unsigned y=0;y<2;y++)for(unsigned x=0;x<256;x++)CHECK(mapped[y*256+x]==(x<12?(uint8_t)(y*17+x):0xa5));
    AT(dst,9,Unmap)(dst,0,&empty);
    puts("V02L RESIDENCY GUEST PASS restored=2 bytes=512 refcount=1 invalid_rejected=4");
    // Change the upload pattern after the buffer-copy oracle. Otherwise
    // an omitted texture copy would falsely pass against old readback.
    CHECK(!AT(dev,35,Pageables)(dev,1,&both[1]));
    CHECK(!AT(dev,34,Pageables)(dev,1,&both[1]));
    CHECK(!AT(upload,8,Map)(upload,0,&full,(void **)&mapped));
    for(unsigned y=0;y<2;y++)for(unsigned x=0;x<12;x++)mapped[y*256+x]=(uint8_t)(0x40+y*31+x);
    AT(upload,9,Unmap)(upload,0,&full);
    D3D12_RESOURCE_DESC tex={0};tex.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D;tex.Width=3;tex.Height=2;tex.DepthOrArraySize=tex.MipLevels=1;tex.Format=DXGI_FORMAT_R8G8B8A8_UNORM;tex.SampleDesc.Count=1;tex.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN;
    D3D12_RESOURCE_ALLOCATION_INFO ai={0};CHECK(AT(dev,25,AllocInfo)(&ai,dev,0,1,&tex)==&ai&&ai.SizeInBytes>=24&&ai.SizeInBytes<=4*1024*1024&&ai.Alignment>=65536&&ai.SizeInBytes%ai.Alignment==0);
    uint64_t stride=ai.SizeInBytes;
    D3D12_RESOURCE_DESC queries[2]={tex,tex};CHECK(AT(dev,25,AllocInfo)(&ai,dev,0,2,queries)==&ai&&ai.SizeInBytes==stride*2);
    D3D12_HEAP_DESC hd={0};hd.SizeInBytes=stride*2;hd.Properties.Type=D3D12_HEAP_TYPE_DEFAULT;hd.Properties.CreationNodeMask=hd.Properties.VisibleNodeMask=1;hd.Flags=D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES;
    void *heap=NULL,*first=NULL,*second=NULL,*bad=(void *)1;
    CHECK(!AT(dev,28,CreateMemoryHeap)(dev,&hd,&IID_ID3D12Heap,&heap));
    CHECK(!AT(dev,29,CreatePlaced)(dev,heap,0,&tex,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&first));
    CHECK(!AT(dev,29,CreatePlaced)(dev,heap,stride,&tex,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&second));
    CHECK(AT(dev,29,CreatePlaced)(dev,heap,0,&tex,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&bad)==E_INVALIDARG&&!bad);
    CHECK(AT(dev,29,CreatePlaced)(dev,heap,4,&tex,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&bad)==E_INVALIDARG&&!bad);
    CHECK(AT(dev,29,CreatePlaced)(dev,heap,2*stride,&tex,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&bad)==E_INVALIDARG&&!bad);
    if(getenv("WORMHOLE_NATIVE_TEST_IMAGE_PLACEMENT")){
        // Independent heaps can use identical offsets. Repeated release
        // and replacement must not leave stale extents or lose live ones.
        void *other=NULL,*view=NULL;
        CHECK(!AT(dev,28,CreateMemoryHeap)(dev,&hd,&IID_ID3D12Heap,&other));
        CHECK(!AT(dev,29,CreatePlaced)(dev,other,0,&tex,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&view));
        CHECK(AT(view,2,Release)(view)==0);
        CHECK(AT(other,2,Release)(other)==0);
        for(unsigned pass=0;pass<16;pass++){
            CHECK(AT(first,2,Release)(first)==0);
            first=NULL;
            CHECK(AT(dev,29,CreatePlaced)(dev,heap,stride,&tex,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&bad)==E_INVALIDARG&&!bad);
            CHECK(!AT(dev,29,CreatePlaced)(dev,heap,0,&tex,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&first));
        }
        puts("V02M IMAGE INDEX PASS replacements=16 isolated_heaps=2 live_overlap_rejected=16");
    }
    CHECK(AT(heap,2,Release)(heap)==0);
    CHECK(!AT(alloc,8,NoArg)(alloc)&&!AT(list,10,ResetList)(list,alloc,NULL));
    D3D12_TEXTURE_COPY_LOCATION u={0},t1={0},t2={0},tr={0};
    u.pResource=(ID3D12Resource *)upload;u.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT;
    u.PlacedFootprint.Footprint=(D3D12_SUBRESOURCE_FOOTPRINT){DXGI_FORMAT_R8G8B8A8_UNORM,3,2,1,256};
    t1.pResource=(ID3D12Resource *)first;t1.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
    t2.pResource=(ID3D12Resource *)second;t2.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
    tr=u;tr.pResource=(ID3D12Resource *)dst;
    D3D12_RESOURCE_BARRIER barrier={0};barrier.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;barrier.Transition.Subresource=D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;barrier.Transition.StateBefore=D3D12_RESOURCE_STATE_COPY_DEST;barrier.Transition.StateAfter=D3D12_RESOURCE_STATE_COPY_SOURCE;
    AT(list,16,TextureCopy)(list,&t1,0,0,0,&u,NULL);
    barrier.Transition.pResource=(ID3D12Resource *)first;AT(list,26,Barrier)(list,1,&barrier);
    AT(list,16,TextureCopy)(list,&t2,0,0,0,&t1,NULL);
    barrier.Transition.pResource=(ID3D12Resource *)second;AT(list,26,Barrier)(list,1,&barrier);
    AT(list,16,TextureCopy)(list,&tr,0,0,0,&t2,NULL);
    CHECK(!AT(list,9,NoArg)(list));AT(queue,10,Execute)(queue,1,lists);
    CHECK(!AT(dst,8,Map)(dst,0,&full,(void **)&mapped));
    for(unsigned y=0;y<2;y++)for(unsigned x=0;x<256;x++)CHECK(mapped[y*256+x]==(x<12?(uint8_t)(0x40+y*31+x):0xa5));
    AT(dst,9,Unmap)(dst,0,&empty);
    AT(list,2,Release)(list);AT(alloc,2,Release)(alloc);AT(queue,2,Release)(queue);
    CHECK(AT(first,2,Release)(first)==0&&AT(second,2,Release)(second)==0);
    CHECK(!AT(dev,35,Pageables)(dev,1,one));CHECK(AT(upload,2,Release)(upload)==0);
    CHECK(AT(dst,2,Release)(dst)==0&&AT(dev,2,Release)(dev)==0);
    FreeLibrary(m);puts("V02M TEXTURE HEAP GUEST PASS images=2 pixels=6 overlap_rejected=1 misaligned_rejected=1 bounds_rejected=1 retained=1 cleanup=1");
    return 0;
}
