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

typedef struct { uint64_t token; uint32_t resource_count,padding; void *const *resources; } PresentPlane;
typedef HRESULT (WINAPI *Present)(void *,UINT,const PresentPlane *,const void *);
#define CHECK(x) do{if(!(x)){fprintf(stderr,"failed at line %d\n",__LINE__);return 1;}}while(0)
/* The hosted control process receives the exact native window identity
 * from the host receipt; no unrelated windows are inspected or changed. */
static int handshake(const char *ready,const char *ack){
    FILE *f=fopen(ready,"wb");if(!f)return 0;
    if(fclose(f))return 0;
    for(unsigned i=0;i<600;i++){
        f=fopen(ack,"rb");if(f){fclose(f);return 1;}
        Sleep(25);
    }
    return 0;
}
int main(void){
    HMODULE m=LoadLibraryA("d3d12_xs_native.dll");CHECK(m);
    Factory factory=(Factory)(Slot)GetProcAddress(m,"D3D12XboxCreateDevice");CHECK(factory);
    uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};void *d=NULL;
    CHECK(!factory(NULL,params,&IID_ID3D12Device,&d));
    D3D12_HEAP_PROPERTIES heap={0};heap.Type=D3D12_HEAP_TYPE_DEFAULT;heap.CreationNodeMask=heap.VisibleNodeMask=1;
    D3D12_RESOURCE_DESC im={0};im.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D;im.Width=im.Height=64;im.DepthOrArraySize=im.MipLevels=1;im.Format=DXGI_FORMAT_R8G8B8A8_UNORM;im.SampleDesc.Count=1;im.Flags=D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    void *image=NULL,*dh=NULL,*q=NULL,*a=NULL,*l=NULL;
    CHECK(!AT(d,27,CreateRes)(d,&heap,0,&im,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,&image));
    D3D12_DESCRIPTOR_HEAP_DESC hd={0};hd.Type=D3D12_DESCRIPTOR_HEAP_TYPE_RTV;hd.NumDescriptors=1;
    CHECK(!AT(d,14,CreateHeap)(d,&hd,&IID_ID3D12DescriptorHeap,&dh));
    D3D12_CPU_DESCRIPTOR_HANDLE h={AT(dh,9,CpuHandle)(dh)};AT(d,20,CreateRtv)(d,image,NULL,h);
    D3D12_COMMAND_QUEUE_DESC qd={0};uint32_t ld[4]={0,0,1,0};
    CHECK(!AT(d,8,CreateQueue)(d,&qd,&IID_ID3D12CommandQueue,&q)&&!AT(d,9,CreateAlloc)(d,0,&IID_ID3D12CommandAllocator,&a)&&!AT(d,73,CreateList)(d,ld,a,NULL,&IID_ID3D12GraphicsCommandList,&l));
    void *resources[]={image};PresentPlane plane={11,1,0,resources};
    CHECK(AT(q,30,Present)(q,1,&plane,NULL)==E_INVALIDARG);
    D3D12_RESOURCE_BARRIER b={0};b.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;b.Transition.pResource=(ID3D12Resource *)image;b.Transition.Subresource=D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;b.Transition.StateBefore=D3D12_RESOURCE_STATE_RENDER_TARGET;b.Transition.StateAfter=D3D12_RESOURCE_STATE_COPY_SOURCE;
    const char *flag=getenv("WORMHOLE_NATIVE_DYNAMIC_PRESENT");int dynamic=flag&&!strcmp(flag,"1");
    int control=dynamic&&getenv("WORMHOLE_NATIVE_TEST_WSI_CONTROL")!=NULL;
    const UINT widths[]={64,96,96,32},heights[]={64,48,48,64};
    for(unsigned i=0;i<(dynamic?4u:2u);i++){
        if(i){
            CHECK(!AT(a,8,NoArg)(a)&&!AT(l,10,ResetList)(l,a,NULL));
            if(dynamic&&(im.Width!=widths[i]||im.Height!=heights[i])){
                AT(image,2,Release)(image);image=NULL;im.Width=widths[i];im.Height=heights[i];
                CHECK(!AT(d,27,CreateRes)(d,&heap,0,&im,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,&image));
                AT(d,20,CreateRtv)(d,image,NULL,h);resources[0]=image;b.Transition.pResource=(ID3D12Resource *)image;
            }else{
                D3D12_RESOURCE_BARRIER reverse=b;reverse.Transition.StateBefore=b.Transition.StateAfter;reverse.Transition.StateAfter=b.Transition.StateBefore;AT(l,26,Barrier)(l,1,&reverse);
            }
        }
        /* Keep all four synthetic frame colors inside the provider's UNORM contract. */
        FLOAT red=(FLOAT)i/3.0f;
        if(!dynamic)red=(FLOAT)i;
        FLOAT color[4]={red,1.0f-red,0,1};AT(l,52,ClearRtv)(l,h,color,0,NULL);AT(l,26,Barrier)(l,1,&b);
        CHECK(!AT(l,9,NoArg)(l));void *lists[]={l};AT(q,10,Execute)(q,1,lists);
        if(control&&i==2)CHECK(handshake("wsi-resize-ready","wsi-resize-ack"));
        plane.token=11+i;CHECK(!AT(q,30,Present)(q,1,&plane,NULL));
    }
    if(control){
        CHECK(handshake("wsi-close-ready","wsi-close-ack"));
        plane.token=15;CHECK(AT(q,30,Present)(q,1,&plane,NULL)==E_INVALIDARG);
        plane.token=16;CHECK(AT(q,30,Present)(q,1,&plane,NULL)==E_INVALIDARG);
        puts("MVP WSI CONTROL PASS external_resize=1 close_rejected=2");
    }
    AT(l,2,Release)(l);AT(a,2,Release)(a);AT(q,2,Release)(q);AT(dh,2,Release)(dh);AT(image,2,Release)(image);CHECK(AT(d,2,Release)(d)==0);FreeLibrary(m);
    if(dynamic)puts("MVP WSI DYNAMIC PASS frames=4 source_extents=3 tokens=11,12,13,14");
    else puts("V06S XBOX PRESENT PASS frames=2 tokens=11,12");
    return 0;
}
