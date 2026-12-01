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
#define CHECK(x) do{if(!(x)){fprintf(stderr,"V02L sparse guest failed line=%d\n",__LINE__);return 1;}}while(0)
typedef HRESULT (WINAPI *Factory)(void *,const void *,const GUID *,void **);
typedef ULONG (WINAPI *Release)(void *);
typedef HRESULT (WINAPI *WhHeapCreate)(void *,const D3D12_HEAP_DESC *,const GUID *,void **);
typedef HRESULT (WINAPI *CreatePlaced)(void *,void *,uint64_t,const D3D12_RESOURCE_DESC *,D3D12_RESOURCE_STATES,const D3D12_CLEAR_VALUE *,const GUID *,void **);
typedef HRESULT (WINAPI *Reserved)(void *,const D3D12_RESOURCE_DESC *,D3D12_RESOURCE_STATES,const D3D12_CLEAR_VALUE *,const GUID *,void **);
typedef void (WINAPI *Tiling)(void *,void *,UINT *,D3D12_PACKED_MIP_INFO *,D3D12_TILE_SHAPE *,UINT *,UINT,D3D12_SUBRESOURCE_TILING *);
typedef void (WINAPI *Update)(void *,void *,UINT,const D3D12_TILED_RESOURCE_COORDINATE *,const D3D12_TILE_REGION_SIZE *,void *,UINT,const D3D12_TILE_RANGE_FLAGS *,const UINT *,const UINT *,D3D12_TILE_MAPPING_FLAGS);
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
typedef HRESULT (WINAPI *HeapProps)(void *,D3D12_HEAP_PROPERTIES *,D3D12_HEAP_FLAGS *);
#define PAGE 65536u
static void tile(void *q,void *r,void *h,UINT x,UINT index,UINT n){
    D3D12_TILED_RESOURCE_COORDINATE c={x,0,0,0};
    D3D12_TILE_REGION_SIZE size={n,FALSE,0,0,0};
    D3D12_TILE_RANGE_FLAGS flags=h?D3D12_TILE_RANGE_FLAG_NONE:D3D12_TILE_RANGE_FLAG_NULL;
    UINT count=n;
    AT(q,8,Update)(q,r,1,&c,&size,h,1,&flags,&index,&count,D3D12_TILE_MAPPING_FLAG_NONE);
}
int main(void){
    HMODULE m=LoadLibraryA("d3d12_xs_native.dll");CHECK(m);
    Factory factory=(Factory)(Slot)GetProcAddress(m,"D3D12XboxCreateDevice");CHECK(factory);
    uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};void *dev=NULL;
    CHECK(!factory(NULL,params,&IID_ID3D12Device,&dev));
    const UINT upper=getenv("WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB")?67:2;
    const UINT physical=upper>2?64:0;
    D3D12_HEAP_DESC hd={0};hd.SizeInBytes=upper>2?66*PAGE:3*PAGE;hd.Properties.Type=D3D12_HEAP_TYPE_DEFAULT;hd.Properties.CreationNodeMask=hd.Properties.VisibleNodeMask=1;hd.Flags=D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS;
    void *heap=NULL,*r=NULL,*placed=NULL,*upload=NULL,*dst=NULL,*queue=NULL,*alloc=NULL,*list=NULL;
    CHECK(!AT(dev,28,WhHeapCreate)(dev,&hd,&IID_ID3D12Heap,&heap));
    D3D12_RESOURCE_DESC desc={0};desc.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER;desc.Width=(uint64_t)(upper+1)*PAGE;desc.Height=1;desc.DepthOrArraySize=desc.MipLevels=1;desc.SampleDesc.Count=1;desc.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    CHECK(!AT(dev,30,Reserved)(dev,&desc,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&r));
    UINT tiles=0,count=1;D3D12_PACKED_MIP_INFO packed={0};D3D12_TILE_SHAPE shape={0};D3D12_SUBRESOURCE_TILING tiling={0};
    AT(dev,42,Tiling)(dev,r,&tiles,&packed,&shape,&count,0,&tiling);
    CHECK(tiles==upper+1&&count==1&&shape.WidthInTexels==PAGE&&shape.HeightInTexels==1&&tiling.WidthInTiles==upper+1&&tiling.HeightInTiles==1&&tiling.StartTileIndexInOverallResource==0&&packed.NumStandardMips==1);
    D3D12_HEAP_PROPERTIES props={0};CHECK(AT(r,14,HeapProps)(r,&props,NULL)==E_INVALIDARG);
    void *ptr=NULL;CHECK(AT(r,8,Map)(r,0,NULL,&ptr)==E_INVALIDARG&&!ptr);
    desc.Width=64;
    CHECK(!AT(dev,29,CreatePlaced)(dev,heap,2*PAGE,&desc,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&placed));
    props.Type=D3D12_HEAP_TYPE_UPLOAD;props.CreationNodeMask=props.VisibleNodeMask=1;
    CHECK(!AT(dev,27,CreateRes)(dev,&props,0,&desc,D3D12_RESOURCE_STATE_GENERIC_READ,NULL,&IID_ID3D12Resource,&upload));
    props.Type=D3D12_HEAP_TYPE_READBACK;CHECK(!AT(dev,27,CreateRes)(dev,&props,0,&desc,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&dst));
    D3D12_COMMAND_QUEUE_DESC q={0};q.Type=D3D12_COMMAND_LIST_TYPE_COPY;uint32_t ld[4]={D3D12_COMMAND_LIST_TYPE_COPY,0,1,0};
    CHECK(!AT(dev,8,CreateQueue)(dev,&q,&IID_ID3D12CommandQueue,&queue)&&!AT(dev,9,CreateAlloc)(dev,q.Type,&IID_ID3D12CommandAllocator,&alloc)&&!AT(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list));
    D3D12_RANGE empty={0,0},full={0,64};uint8_t *mapped=NULL;void *lists[]={list};
    D3D12_TILED_RESOURCE_COORDINATE coords[2]={{0,0,0,0},{upper,0,0,0}};
    D3D12_TILE_REGION_SIZE sizes[2]={{1,FALSE,0,0,0},{1,FALSE,0,0,0}};
    D3D12_TILE_RANGE_FLAGS flags[2]={D3D12_TILE_RANGE_FLAG_NONE,D3D12_TILE_RANGE_FLAG_NONE};
    UINT offsets[2]={physical,physical+1},counts[2]={1,1};
    AT(queue,8,Update)(queue,r,2,coords,sizes,heap,2,flags,offsets,counts,D3D12_TILE_MAPPING_FLAG_NONE);
    void *bad=(void *)1;
    CHECK(AT(dev,29,CreatePlaced)(dev,heap,(uint64_t)physical*PAGE,&desc,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&bad)==E_INVALIDARG&&!bad);
    CHECK(!AT(upload,8,Map)(upload,0,&empty,(void **)&mapped));for(unsigned i=0;i<64;i++)mapped[i]=(uint8_t)(i^0x9a);AT(upload,9,Unmap)(upload,0,&full);
    AT(list,15,Copy)(list,r,0,upload,0,64);
    AT(list,15,Copy)(list,r,(uint64_t)upper*PAGE,upload,0,64);
    AT(list,15,Copy)(list,placed,0,upload,0,64);CHECK(!AT(list,9,NoArg)(list));AT(queue,10,Execute)(queue,1,lists);
    CHECK(!AT(alloc,8,NoArg)(alloc)&&!AT(list,10,ResetList)(list,alloc,NULL));
    flags[0]=flags[1]=D3D12_TILE_RANGE_FLAG_NULL;
    AT(queue,8,Update)(queue,r,2,coords,sizes,NULL,2,flags,NULL,counts,D3D12_TILE_MAPPING_FLAG_NONE);
    tile(queue,r,heap,upper-1,physical,2);
    // Keep old backing alive across cross-heap replacement, and then
    // prove the released physical tile still contains its original bytes.
    void *alternate=NULL;hd.SizeInBytes=PAGE;
    CHECK(!AT(dev,28,WhHeapCreate)(dev,&hd,&IID_ID3D12Heap,&alternate));
    tile(queue,r,alternate,upper-1,0,1);
    tile(queue,r,alternate,upper-1,0,1); // exact no-op
    CHECK(AT(alternate,2,Release)(alternate)==1);
    tile(queue,r,heap,upper-1,physical,1);
    CHECK(AT(heap,2,Release)(heap)==3); // two mappings and one placed view retain pool
    AT(list,15,Copy)(list,dst,0,r,(uint64_t)(upper-1)*PAGE,64);CHECK(!AT(list,9,NoArg)(list));AT(queue,10,Execute)(queue,1,lists);
    CHECK(!AT(dst,8,Map)(dst,0,&full,(void **)&mapped));for(unsigned i=0;i<64;i++)CHECK(mapped[i]==(uint8_t)(i^0x9a));AT(dst,9,Unmap)(dst,0,&empty);
    CHECK(!AT(alloc,8,NoArg)(alloc)&&!AT(list,10,ResetList)(list,alloc,NULL));
    CHECK(!AT(upload,8,Map)(upload,0,&empty,(void **)&mapped));for(unsigned i=0;i<64;i++)mapped[i]=(uint8_t)(i^0x3c);AT(upload,9,Unmap)(upload,0,&full);
    AT(list,15,Copy)(list,placed,0,upload,0,64);AT(list,15,Copy)(list,dst,0,placed,0,64);
    CHECK(!AT(list,9,NoArg)(list));AT(queue,10,Execute)(queue,1,lists);
    CHECK(!AT(dst,8,Map)(dst,0,&full,(void **)&mapped));for(unsigned i=0;i<64;i++)CHECK(mapped[i]==(uint8_t)(i^0x3c));AT(dst,9,Unmap)(dst,0,&empty);
    CHECK(!AT(alloc,8,NoArg)(alloc)&&!AT(list,10,ResetList)(list,alloc,NULL));
    AT(list,15,Copy)(list,dst,0,r,0,64);CHECK(AT(list,9,NoArg)(list)==E_INVALIDARG);
    AT(list,2,Release)(list);AT(alloc,2,Release)(alloc);AT(queue,2,Release)(queue);
    CHECK(AT(r,2,Release)(r)==0);CHECK(AT(placed,2,Release)(placed)==0);AT(upload,2,Release)(upload);AT(dst,2,Release)(dst);CHECK(AT(dev,2,Release)(dev)==0);
    FreeLibrary(m);puts("V02L XBOX REGIONS PASS sparse_tiles=2 placed_views=1 disjoint=2 bytes=128 overlap_rejected=1 hole_rejected=1 heap_retained=1 cleanup=1");
    if(upper>2)puts("V02L LARGE SPARSE XBOX PASS virtual_tiles=68 pool_tiles=66 high_index_remap=1");
    puts("V02L REPLACEMENT XBOX PASS cross_heap=2 noop=1 old_bytes_retained=1");
    return 0;
}
