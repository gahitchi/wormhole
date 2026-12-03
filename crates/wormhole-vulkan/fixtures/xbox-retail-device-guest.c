/* SPDX-License-Identifier: GPL-3.0-only */
#include <windows.h>
#include <initguid.h>
#include <d3d12.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static const GUID device11={0x5405c344,0xd457,0x444e,{0xb4,0xdd,0x23,0x66,0xe4,0x5a,0xee,0x39}};
static const GUID list6={0xc3827890,0x4024,0x474c,{0x98,0xcf,0x64,0x5b,0x51,0xdc,0x48,0x74}};
typedef HRESULT (WINAPI *CreateList)(void *,const UINT *,void *,void *,const GUID *,void **);
typedef void (WINAPI *CacheBarrier)(void *,UINT,UINT,uint64_t,uint64_t);
typedef void (WINAPI *Execute)(void *,UINT,void *const *);
typedef void (WINAPI *Slot)(void);
typedef HRESULT (WINAPI *Factory)(void *,const void *,const GUID *,void **);
typedef HRESULT (WINAPI *Query)(void *,const GUID *,void **);
typedef ULONG (WINAPI *Release)(void *);
typedef HRESULT (WINAPI *CreateQueue)(void *,const D3D12_COMMAND_QUEUE_DESC *,const GUID *,void **);
typedef HRESULT (WINAPI *ComputeQueue)(void *,const uint32_t *,const GUID *,void **);
typedef HRESULT (WINAPI *CreateAllocator)(void *,D3D12_COMMAND_LIST_TYPE,const GUID *,void **);
typedef HRESULT (WINAPI *ResetAllocator)(void *);
typedef HRESULT (WINAPI *CreateFence)(void *,uint64_t,D3D12_FENCE_FLAGS,const GUID *,void **);
typedef HRESULT (WINAPI *QueueFence)(void *,void *,uint64_t);
typedef HRESULT (WINAPI *FenceEvent)(void *,uint64_t,HANDLE);
typedef uint64_t (WINAPI *Completed)(void *);
typedef D3D12_HEAP_PROPERTIES *(WINAPI *Properties)(D3D12_HEAP_PROPERTIES *,void *,UINT,D3D12_HEAP_TYPE);
typedef HRESULT (WINAPI *FrameInterval)(void *,void *,UINT,UINT,UINT);
typedef HRESULT (WINAPI *FrameSchedule)(void *,UINT,UINT,const void *,UINT);
typedef HRESULT (WINAPI *FrameWait)(void *,UINT,UINT,const void *,UINT,uint64_t *);
typedef UINT (WINAPI *Increment)(void *,D3D12_DESCRIPTOR_HEAP_TYPE);
typedef HRESULT (WINAPI *CreateDescriptorHeap)(void *,const D3D12_DESCRIPTOR_HEAP_DESC *,const GUID *,void **);
typedef SIZE_T (WINAPI *CpuStart)(void *);
typedef HRESULT (WINAPI *PlaceBuffer)(void *,uint64_t,const D3D12_RESOURCE_DESC *,UINT,const void *,const GUID *,void **);
typedef D3D12_RESOURCE_DESC *(WINAPI *ResourceDesc)(void *,D3D12_RESOURCE_DESC *);
typedef void (WINAPI *CopyBuffer)(void *,void *,uint64_t,void *,uint64_t,uint64_t);
typedef HRESULT (WINAPI *MapBuffer)(void *,UINT,const D3D12_RANGE *,void **);
typedef void (WINAPI *UnmapBuffer)(void *,UINT,const D3D12_RANGE *);
#define METHOD(object,index,type) ((type)(*(Slot **)(object))[index])
#define CHECK(test) do { if (!(test)) {fprintf(stderr,"retail device check failed at %d\n",__LINE__);return 1;} } while (0)

typedef void *(WINAPI *AllocateHook)(SIZE_T,uint64_t);
typedef void (WINAPI *FreeHook)(void *,uint64_t);
typedef void (WINAPI *SetHooks)(AllocateHook,FreeHook);
typedef void (WINAPI *CopySimple)(void *,UINT,D3D12_CPU_DESCRIPTOR_HANDLE,D3D12_CPU_DESCRIPTOR_HANDLE,D3D12_DESCRIPTOR_HEAP_TYPE);
typedef D3D12_DESCRIPTOR_HEAP_DESC *(WINAPI *GetHeapDesc)(void *,D3D12_DESCRIPTOR_HEAP_DESC *);
static const UINT counts[]={1245184,128,128,4096,2048};
static BYTE *arenas[5];
static unsigned allocations,freed;
static void *WINAPI allocate_descriptor(SIZE_T bytes,uint64_t attributes){
    if(allocations>=5||attributes!=UINT64_C(0x04800004)||bytes!=(SIZE_T)counts[allocations]*32)return NULL;
    return arenas[allocations++];
}
static void WINAPI free_descriptor(void *memory,uint64_t attributes){
    for(unsigned i=0;i<5;i++){
        if(memory==arenas[i] && attributes==UINT64_C(0x04800004) && !(freed&(1u<<i))){
            freed|=1u<<i;return;
        }
    }
    abort();
}
typedef void (WINAPI *WriteSrv)(void *,void *,const D3D12_SHADER_RESOURCE_VIEW_DESC *,D3D12_CPU_DESCRIPTOR_HANDLE);
typedef void (WINAPI *WriteUav)(void *,void *,void *,const D3D12_UNORDERED_ACCESS_VIEW_DESC *,D3D12_CPU_DESCRIPTOR_HANDLE);
typedef void (WINAPI *WriteCbv)(void *,const D3D12_CONSTANT_BUFFER_VIEW_DESC *,D3D12_CPU_DESCRIPTOR_HANDLE);

static int null_view_control(void *dev){
    const UINT srv[]={2,4,9,8,1},uav[]={2,4,5,8,1};
    const UINT srv_type[]={8,9,11,10,0},uav_type[]={8,9,13,10,0};
    D3D12_CPU_DESCRIPTOR_HANDLE dst={(SIZE_T)arenas[0]+32};
    BYTE *guard=(BYTE *)dst.ptr-32;
    CHECK(((BYTE *)dev)[0x18]==1);
    memset(guard,0xab,96);
    for(unsigned i=0;i<5;i++){
        D3D12_SHADER_RESOURCE_VIEW_DESC read={.Format=DXGI_FORMAT_R32_UINT,.ViewDimension=srv[i],
            .Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING};
        D3D12_UNORDERED_ACCESS_VIEW_DESC write={.Format=DXGI_FORMAT_R32_UINT,.ViewDimension=uav[i]};
        uint32_t expected[8]={0};
        expected[3]=srv_type[i]<<28;
        METHOD(dev,18,WriteSrv)(dev,NULL,&read,dst);
        CHECK(!memcmp((void *)dst.ptr,expected,32));
        memset((void *)dst.ptr,0xad,32);
        expected[3]=uav_type[i]<<28;
        METHOD(dev,19,WriteUav)(dev,NULL,NULL,&write,dst);
        CHECK(!memcmp((void *)dst.ptr,expected,32));
    }
    const D3D12_CONSTANT_BUFFER_VIEW_DESC cbv={0};
    const uint32_t expected_cbv[8]={0,0x100000,0,0x2403c};
    METHOD(dev,17,WriteCbv)(dev,&cbv,dst);
    CHECK(!memcmp((void *)dst.ptr,expected_cbv,32));
    for(unsigned i=0;i<32;i++)CHECK(guard[i]==0xab && guard[64+i]==0xab);
    D3D12_CPU_DESCRIPTOR_HANDLE copy={dst.ptr+32};
    METHOD(dev,24,CopySimple)(dev,1,copy,dst,D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    CHECK(!memcmp((void *)copy.ptr,expected_cbv,32));
    return 0;
}
typedef struct {
    D3D12_SHADER_RESOURCE_VIEW_DESC view;
    uint64_t address;
} AddressSrv;
typedef void (WINAPI *WriteAddressSrv)(void *,const D3D12_RESOURCE_DESC *,const AddressSrv *,D3D12_CPU_DESCRIPTOR_HANDLE);

static int raw_view_control(void *dev){
    const SIZE_T size=65536;
    BYTE *data=VirtualAlloc(NULL,size,MEM_COMMIT|MEM_RESERVE,PAGE_READWRITE);
    CHECK(data);
    D3D12_RESOURCE_DESC shape={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=size,
        .Height=1,.DepthOrArraySize=1,.MipLevels=1,.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        .Flags=(D3D12_RESOURCE_FLAGS)0x20004};
    void *resource=NULL;
    CHECK(METHOD(dev,133,PlaceBuffer)(dev,(uintptr_t)data,&shape,UINT32_MAX,NULL,&IID_ID3D12Resource,&resource)==S_OK);
    AddressSrv read={.view={.Format=DXGI_FORMAT_R32_TYPELESS,.ViewDimension=D3D12_SRV_DIMENSION_BUFFER,
        .Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        .Buffer={.FirstElement=5,.NumElements=19,.Flags=D3D12_BUFFER_SRV_FLAG_RAW}},.address=(uintptr_t)data};
    D3D12_UNORDERED_ACCESS_VIEW_DESC write={.Format=DXGI_FORMAT_R32_TYPELESS,.ViewDimension=D3D12_UAV_DIMENSION_BUFFER,
        .Buffer={.FirstElement=5,.NumElements=19,.Flags=D3D12_BUFFER_UAV_FLAG_RAW}};
    uint64_t start=(uintptr_t)data+20;
    const uint32_t expected[8]={(uint32_t)start,(uint32_t)(start>>32),76,0x31016fac};
    BYTE *region=arenas[0]+128;
    memset(region,0xa9,160);
    D3D12_CPU_DESCRIPTOR_HANDLE dst={(SIZE_T)region+32};
    METHOD(dev,70,WriteAddressSrv)(dev,&shape,&read,dst);
    dst.ptr+=32;
    METHOD(dev,18,WriteSrv)(dev,resource,&read.view,dst);
    dst.ptr+=32;
    METHOD(dev,19,WriteUav)(dev,resource,NULL,&write,dst);
    for(unsigned i=1;i<=3;i++)CHECK(!memcmp(region+32*i,expected,sizeof(expected)));
    for(unsigned i=0;i<32;i++)CHECK(region[i]==0xa9 && region[128+i]==0xa9);
    /* Title's addressed single-record view followed by a placed subrange
     * starting at element one. Check all 32 bytes and adjacent slots. */
    read.view.Format=DXGI_FORMAT_UNKNOWN;
    read.view.Buffer=(D3D12_BUFFER_SRV){.NumElements=1,.StructureByteStride=2048};
    D3D12_RESOURCE_DESC exact=shape;
    exact.Width=2048;
    memset(region,0xa9,128);
    dst.ptr=(SIZE_T)region+32;
    METHOD(dev,70,WriteAddressSrv)(dev,&exact,&read,dst);
    uint64_t base=read.address;
    uint32_t structured[8]={(uint32_t)base,(uint32_t)(base>>32)|0x08000000u,1,0x01016facu};
    CHECK(!memcmp(region+32,structured,sizeof(structured)));
    read.view.Buffer=(D3D12_BUFFER_SRV){.FirstElement=1,.NumElements=3,.StructureByteStride=12};
    dst.ptr+=32;
    METHOD(dev,18,WriteSrv)(dev,resource,&read.view,dst);
    base+=12;
    structured[0]=(uint32_t)base;structured[1]=(uint32_t)(base>>32)|0x000c0000u;structured[2]=3;
    CHECK(!memcmp(region+64,structured,sizeof(structured)));
    for(unsigned i=0;i<32;i++)CHECK(region[i]==0xa9&&region[96+i]==0xa9);
    puts("V07_STRUCTURED_SRV_CONTROL=PASS slots=70,18 stride=2048,12 records=1,3");
    CHECK(!METHOD(resource,2,Release)(resource));
    CHECK(VirtualFree(data,0,MEM_RELEASE));
    return 0;
}
static const struct { unsigned dxgi,texel,gfx,components; } typed_cases[]={
    {2,16,77,4},
    {3,16,75,4},
    {4,16,76,4},
    {10,8,71,4},
    {11,8,65,4},
    {12,8,69,4},
    {13,8,66,4},
    {14,8,70,4},
    {16,8,64,2},
    {17,8,62,2},
    {18,8,63,2},
    {28,4,56,4},
    {29,4,130,4},
    {30,4,60,4},
    {31,4,57,4},
    {32,4,61,4},
    {34,4,29,2},
    {35,4,23,2},
    {36,4,27,2},
    {37,4,24,2},
    {38,4,28,2},
    {41,4,22,1},
    {42,4,20,1},
    {43,4,21,1},
    {49,2,14,2},
    {50,2,18,2},
    {51,2,15,2},
    {52,2,19,2},
    {54,2,13,1},
    {56,2,7,1},
    {57,2,11,1},
    {58,2,8,1},
    {59,2,12,1},
    {61,1,1,1},
    {62,1,5,1},
    {63,1,2,1},
    {64,1,6,1},
};
static int xg_address_srv_control(void *dev){
    BYTE *data=VirtualAlloc(NULL,65536,MEM_COMMIT|MEM_RESERVE,PAGE_READWRITE);
    CHECK(data && !((uintptr_t)data&4095));
    D3D12_RESOURCE_DESC shape={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Alignment=4096,
        .Width=1,.Height=1,.DepthOrArraySize=1,.MipLevels=1,.Format=DXGI_FORMAT_R8G8B8A8_UNORM,
        .SampleDesc={1,0},.Layout=(D3D12_TEXTURE_LAYOUT)261,.Flags=(D3D12_RESOURCE_FLAGS)0x00300000u};
    AddressSrv read={.view={.Format=DXGI_FORMAT_R8G8B8A8_UNORM,.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE2D,
        .Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,.Texture2D={.MipLevels=1}},.address=(uintptr_t)data};
    BYTE *region=arenas[0]+128;
    memset(region,0xa9,192);
    D3D12_CPU_DESCRIPTOR_HANDLE dst={(SIZE_T)region+32};
    METHOD(dev,70,WriteAddressSrv)(dev,&shape,&read,dst);
    const uint64_t address=(uintptr_t)data;
    const uint32_t rgba[8]={(uint32_t)(address>>8),((uint32_t)(address>>40)&255u)|0x03800000u,
        0x80000000u,0x90500facu,0,0x00400000u,0,0};
    CHECK(!memcmp((void *)dst.ptr,rgba,32));
    /* B,G,forced zero,forced one -> hardware selectors 6,5,0,1. */
    read.view.Shader4ComponentMapping=0x1000u|2u|(1u<<3)|(4u<<6)|(5u<<9);
    shape.Alignment=0;read.view.Texture2D.MipLevels=UINT32_MAX;
    dst.ptr+=32;METHOD(dev,70,WriteAddressSrv)(dev,&shape,&read,dst);
    uint32_t remap[8];memcpy(remap,rgba,32);remap[3]=0x9050022eu;
    CHECK(!memcmp((void *)dst.ptr,remap,32));
    /* Same encoder must retain the previously accepted R8 record. */
    shape.Width=256;shape.Height=128;shape.Format=DXGI_FORMAT_R8_UNORM;
    read.view.Format=DXGI_FORMAT_R8_UNORM;read.view.Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING;
    dst.ptr+=32;METHOD(dev,70,WriteAddressSrv)(dev,&shape,&read,dst);
    const uint32_t r8[8]={(uint32_t)(address>>8),((uint32_t)(address>>40)&255u)|0xc0100000u,
        0x801fc03fu,0x90500204u,0,0x00400000u,0,0};
    CHECK(!memcmp((void *)dst.ptr,r8,32));
    METHOD(dev,24,CopySimple)(dev,1,(D3D12_CPU_DESCRIPTOR_HANDLE){(SIZE_T)region+128},
        (D3D12_CPU_DESCRIPTOR_HANDLE){(SIZE_T)region+32},D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
    CHECK(!memcmp(region+128,rgba,32));
    for(unsigned i=0;i<32;i++)CHECK(region[i]==0xa9&&region[160+i]==0xa9);
    printf("V07_XG_ADDRESS_SRV_CONTROL=PASS formats=2 records=4 guards=64\n");
    /* Independent expected T# format and channel selectors for each type. */
    shape.Width=1;shape.Height=1;shape.Alignment=4096;
    read.view.Texture2D.MipLevels=1;read.view.Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING;
    for(unsigned i=0;i<sizeof(typed_cases)/sizeof(typed_cases[0]);i++){
        shape.Format=(DXGI_FORMAT)typed_cases[i].dxgi;read.view.Format=shape.Format;
        memset(region,0xa9,96);dst.ptr=(SIZE_T)region+32;
        METHOD(dev,70,WriteAddressSrv)(dev,&shape,&read,dst);
        unsigned selectors=0;
        for(unsigned j=0;j<4;j++)selectors|=(j<typed_cases[i].components?4u+j:j==3?1u:0u)<<(3*j);
        const uint32_t expected[8]={(uint32_t)(address>>8),((uint32_t)(address>>40)&255u)|(typed_cases[i].gfx<<20),
            0x80000000u,0x90500000u|selectors,0,0x00400000u,0,0};
        CHECK(!memcmp((void *)dst.ptr,expected,32));
        for(unsigned j=0;j<32;j++)CHECK(region[j]==0xa9&&region[64+j]==0xa9);
        fprintf(stderr,"V07_TYPED_SRV_CONTROL=PASS format=%u\n",typed_cases[i].dxgi);fflush(stderr);
    }
    fprintf(stderr,"V07_TYPED_SRV_MATRIX=PASS formats=%u\n",(unsigned)(sizeof(typed_cases)/sizeof(typed_cases[0])));fflush(stderr);
    shape.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE3D;shape.DepthOrArraySize=2;
    read.view.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE3D;
    read.view.Texture3D=(D3D12_TEX3D_SRV){.MipLevels=1};
    for(unsigned i=0;i<sizeof(typed_cases)/sizeof(typed_cases[0]);i++){
        shape.Format=(DXGI_FORMAT)typed_cases[i].dxgi;read.view.Format=shape.Format;
        memset(region,0xa9,96);dst.ptr=(SIZE_T)region+32;
        METHOD(dev,70,WriteAddressSrv)(dev,&shape,&read,dst);
        unsigned selectors=0;
        for(unsigned j=0;j<4;j++)selectors|=(j<typed_cases[i].components?4u+j:j==3?1u:0u)<<(3*j);
        const uint32_t expected[8]={(uint32_t)(address>>8),((uint32_t)(address>>40)&255u)|(typed_cases[i].gfx<<20),
            0x80000000u,0xa0500000u|selectors,1,0x00400000u,0,0};
        CHECK(!memcmp((void *)dst.ptr,expected,32));
        for(unsigned j=0;j<32;j++)CHECK(region[j]==0xa9&&region[64+j]==0xa9);
        fprintf(stderr,"V07_VOLUME_SRV_CONTROL=PASS format=%u\n",typed_cases[i].dxgi);fflush(stderr);
    }
    fprintf(stderr,"V07_VOLUME_SRV_MATRIX=PASS formats=%u\n",(unsigned)(sizeof(typed_cases)/sizeof(typed_cases[0])));fflush(stderr);
    CHECK(VirtualFree(data,0,MEM_RELEASE));
    return 0;
}
static int msaa_control(void *dev,SIZE_T rtv);
static int info2_control(void *dev);
static int attachment_control(void *dev);
static int native_view_control(void *dev);
static int array_control(void *dev,uint64_t limit);
static int cube_array_control(void *dev,uint64_t limit);
static int line_matrix(void *dev,uint64_t limit);
static int descriptor_arena_control(void *dev,uint64_t limit){
    WCHAR path[1024];
    DWORD length=GetEnvironmentVariableW(L"WORMHOLE_RETAIL_CONTROL_XMEM",path,1024);
    CHECK(length && length<1024);
    HMODULE xmem=LoadLibraryExW(path,NULL,LOAD_WITH_ALTERED_SEARCH_PATH);
    CHECK(xmem);
    SetHooks set_hooks=(SetHooks)(Slot)GetProcAddress(xmem,"XMemSetAllocationHooks");
    CHECK(set_hooks);
    CreateDescriptorHeap create_heap=METHOD(dev,14,CreateDescriptorHeap);
    D3D12_DESCRIPTOR_HEAP_DESC invalid={.Type=D3D12_DESCRIPTOR_HEAP_TYPE_DSV,.NumDescriptors=1,
        .Flags=D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,.NodeMask=1};
    void *bad=(void *)1;
    CHECK(create_heap(dev,&invalid,&IID_ID3D12DescriptorHeap,&bad)==E_INVALIDARG && !bad);
    set_hooks(allocate_descriptor,free_descriptor);
    void *heaps[5]={0};
    for(unsigned i=0;i<5;i++){
        D3D12_DESCRIPTOR_HEAP_DESC desc={.Type=(D3D12_DESCRIPTOR_HEAP_TYPE)(i>1?i-1:i),
            .NumDescriptors=counts[i],.Flags=i<2?D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE:0,.NodeMask=1};
        SIZE_T bytes=(SIZE_T)counts[i]*32;
        arenas[i]=VirtualAlloc(NULL,bytes,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);
        CHECK(arenas[i]);
        CHECK(create_heap(dev,&desc,&IID_ID3D12DescriptorHeap,&heaps[i])==S_OK && heaps[i]);
        D3D12_DESCRIPTOR_HEAP_DESC returned;
        CHECK(METHOD(heaps[i],8,GetHeapDesc)(heaps[i],&returned)==&returned && !memcmp(&returned,&desc,sizeof(desc)));
        CHECK(METHOD(heaps[i],9,CpuStart)(heaps[i])==(SIZE_T)arenas[i]);
        CHECK(METHOD(heaps[i],10,CpuStart)(heaps[i])==(i<2?(SIZE_T)arenas[i]:0));
        BYTE *last=arenas[i]+bytes-32;
        for(unsigned j=0;j<32;j++)last[j]=(BYTE)(i+j+1);
        METHOD(dev,24,CopySimple)(dev,1,(D3D12_CPU_DESCRIPTOR_HANDLE){(SIZE_T)arenas[i]},
                                  (D3D12_CPU_DESCRIPTOR_HANDLE){(SIZE_T)last},desc.Type);
        CHECK(!memcmp(arenas[i],last,32));
    }
    METHOD(dev,24,CopySimple)(dev,1,(D3D12_CPU_DESCRIPTOR_HANDLE){(SIZE_T)arenas[1]+32},
                              (D3D12_CPU_DESCRIPTOR_HANDLE){(SIZE_T)arenas[2]},D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER);
    CHECK(!memcmp(arenas[1]+32,arenas[2],32));
    CHECK(!null_view_control(dev));
    CHECK(!raw_view_control(dev));
    CHECK(!xg_address_srv_control(dev));
    CHECK(!msaa_control(dev,(SIZE_T)arenas[3]+64));
    CHECK(!info2_control(dev));
    CHECK(!attachment_control(dev));
    CHECK(!native_view_control(dev));
    CHECK(!array_control(dev,limit));
    CHECK(!cube_array_control(dev,limit));
    CHECK(!line_matrix(dev,limit));
    for(unsigned i=0;i<5;i++)CHECK(!METHOD(heaps[i],2,Release)(heaps[i]));
    CHECK(allocations==5 && freed==31);
    set_hooks(NULL,NULL);
    for(unsigned i=0;i<5;i++)CHECK(VirtualFree(arenas[i],0,MEM_RELEASE));
    FreeLibrary(xmem);return 0;
}

static BYTE *allocate_above_window(uint64_t limit,SIZE_T size){
    SYSTEM_INFO system;
    GetSystemInfo(&system);
    uint64_t granularity=system.dwAllocationGranularity;
    uint64_t max=(uintptr_t)system.lpMaximumApplicationAddress;
    for(uint64_t at=limit;at<=max && max-at>=size-1;){
        MEMORY_BASIC_INFORMATION region;
        if(!VirtualQuery((void *)(uintptr_t)at,&region,sizeof(region)))break;
        uint64_t next=(uintptr_t)region.BaseAddress+region.RegionSize;
        if(next<=at)break;
        uint64_t aligned=(at+granularity-1)&~(granularity-1);
        if(region.State==MEM_FREE && aligned<next && next-aligned>=size){
            BYTE *p=VirtualAlloc((void *)(uintptr_t)aligned,size,MEM_COMMIT|MEM_RESERVE,PAGE_READWRITE);
            if(p)return p;
        }
        at=next;
    }
    return NULL;
}
static int placed_buffer_control(void *dev,uint64_t limit){
    const SIZE_T size=131072;
    BYTE *memory=allocate_above_window(limit,size);
    CHECK(memory);
    BYTE *source=memory+4096,*dest=memory+65536+256;
    D3D12_RESOURCE_DESC desc={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=4096,
        .Height=1,.DepthOrArraySize=1,.MipLevels=1,.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        .Flags=(D3D12_RESOURCE_FLAGS)0x20004};
    PlaceBuffer place=METHOD(dev,133,PlaceBuffer);
    void *src=NULL,*dst=NULL,*bad=(void *)1;
    CHECK(place(dev,(uintptr_t)source,&desc,6,NULL,&IID_ID3D12Resource,&bad)==E_NOTIMPL && !bad);
    CHECK(place(dev,(uintptr_t)source,&desc,UINT32_MAX,NULL,&IID_ID3D12Resource,&src)==S_OK && src);
    CHECK(METHOD(dev,44,PlaceBuffer)(dev,(uintptr_t)dest,&desc,D3D12_RESOURCE_STATE_COPY_DEST,
          NULL,&IID_ID3D12Resource,&dst)==S_OK && dst);
    CHECK(METHOD(src,11,Completed)(src)==(uintptr_t)source);
    D3D12_RESOURCE_DESC reported={0};
    CHECK(METHOD(src,10,ResourceDesc)(src,&reported)==&reported && reported.Width==4096 && reported.Flags==desc.Flags);
    void *mapped=NULL;
    D3D12_RANGE written={0,64};
    CHECK(METHOD(src,8,MapBuffer)(src,0,NULL,&mapped)==S_OK && mapped==source);
    memset(mapped,0x5a,64);
    METHOD(src,9,UnmapBuffer)(src,0,&written);
    void *alloc=NULL,*list=NULL,*q=NULL;
    const UINT list_desc[]={D3D12_COMMAND_LIST_TYPE_DIRECT,0,1,0};
    D3D12_COMMAND_QUEUE_DESC qdesc={.Type=D3D12_COMMAND_LIST_TYPE_DIRECT};
    CHECK(METHOD(dev,8,CreateQueue)(dev,&qdesc,&IID_ID3D12CommandQueue,&q)==S_OK);
    CHECK(METHOD(dev,9,CreateAllocator)(dev,qdesc.Type,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
    CHECK(METHOD(dev,73,CreateList)(dev,list_desc,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
    METHOD(list,15,CopyBuffer)(list,dst,4,src,0,64);
    CHECK(METHOD(list,9,ResetAllocator)(list)==S_OK);
    source[5]=0xc3; /* The host must sample the guest at submission. */
    METHOD(q,10,Execute)(q,1,&list);
    CHECK(dest[3]==0 && dest[68]==0 && !memcmp(dest+4,source,64));
    CHECK(!METHOD(list,2,Release)(list));
    CHECK(!METHOD(alloc,2,Release)(alloc));
    CHECK(!METHOD(q,2,Release)(q));
    CHECK(!METHOD(dst,2,Release)(dst));
    CHECK(!METHOD(src,2,Release)(src));
    CHECK(VirtualFree(memory,0,MEM_RELEASE));
    bad=(void *)1;
    CHECK(place(dev,(uintptr_t)source,&desc,UINT32_MAX,NULL,&IID_ID3D12Resource,&bad)==E_INVALIDARG && !bad);
    bad=(void *)1;
    CHECK(place(dev,UINT64_MAX-3,&desc,UINT32_MAX,NULL,&IID_ID3D12Resource,&bad)==E_INVALIDARG && !bad);
    return 0;
}

typedef D3D12_RESOURCE_ALLOCATION_INFO *(WINAPI *AllocInfo)(D3D12_RESOURCE_ALLOCATION_INFO *,void *,UINT,UINT,const D3D12_RESOURCE_DESC *);
typedef HRESULT (WINAPI *SmallCommitted)(void *,const D3D12_HEAP_PROPERTIES *,D3D12_HEAP_FLAGS,const D3D12_RESOURCE_DESC *,D3D12_RESOURCE_STATES,const D3D12_CLEAR_VALUE *,const GUID *,void **);
typedef HRESULT (WINAPI *SmallHeap)(void *,const D3D12_HEAP_DESC *,const GUID *,void **);
typedef HRESULT (WINAPI *SmallPlaced)(void *,void *,uint64_t,const D3D12_RESOURCE_DESC *,D3D12_RESOURCE_STATES,const D3D12_CLEAR_VALUE *,const GUID *,void **);
static int small_typed_control(void *dev,DXGI_FORMAT format){
    D3D12_RESOURCE_DESC desc={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=1,.Height=1,
        .DepthOrArraySize=1,.MipLevels=1,.Format=format,.SampleDesc={1,0},
        .Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN,.Flags=(D3D12_RESOURCE_FLAGS)0x00300000u};
    D3D12_HEAP_PROPERTIES props={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
    D3D12_RESOURCE_ALLOCATION_INFO info;
    AllocInfo query=METHOD(dev,25,AllocInfo);
    CHECK(query(&info,dev,1,1,&desc)==&info && info.Alignment>=65536 && info.SizeInBytes>=65536 && info.SizeInBytes!=UINT64_MAX);
    void *res=NULL;
    CHECK(METHOD(dev,27,SmallCommitted)(dev,&props,D3D12_HEAP_FLAG_NONE,&desc,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&res)==S_OK && res);
    CHECK(!METHOD(res,2,Release)(res));
    desc.Alignment=4096;
    CHECK(query(&info,dev,1,1,&desc)==&info && info.Alignment==4096 && info.SizeInBytes>=4096 && info.SizeInBytes<=65536 && info.SizeInBytes%4096==0);
    uint64_t small=info.SizeInBytes;
    CHECK(METHOD(dev,27,SmallCommitted)(dev,&props,D3D12_HEAP_FLAG_NONE,&desc,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&res)==S_OK && res);
    CHECK(!METHOD(res,2,Release)(res));
    D3D12_HEAP_DESC heap_desc={.SizeInBytes=131072,.Properties=props,.Flags=D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES};
    void *heap=NULL,*placed=NULL,*bad=(void *)1;
    CHECK(METHOD(dev,28,SmallHeap)(dev,&heap_desc,&IID_ID3D12Heap,&heap)==S_OK && heap);
    CHECK(METHOD(dev,29,SmallPlaced)(dev,heap,4096,&desc,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&placed)==S_OK && placed);
    CHECK(FAILED(METHOD(dev,29,SmallPlaced)(dev,heap,4096,&desc,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&bad)) && !bad);
    CHECK(!METHOD(placed,2,Release)(placed));
    CHECK(!METHOD(heap,2,Release)(heap));
    desc.Width=16385;
    CHECK(query(&info,dev,1,1,&desc)==&info && info.SizeInBytes==UINT64_MAX);
    if(format==DXGI_FORMAT_R8G8B8A8_UNORM)printf("V07_SMALL_RGBA_CONTROL=PASS bytes=%llu\n",(unsigned long long)small);
    printf("V07_TYPED_NATIVE_CONTROL=PASS format=%u\n",(unsigned)format);
    return 0;
}
typedef void (WINAPI *CopyTexture)(void *,const D3D12_TEXTURE_COPY_LOCATION *,UINT,UINT,UINT,const D3D12_TEXTURE_COPY_LOCATION *,const D3D12_BOX *);
typedef void (WINAPI *MsaaRtv)(void *,void *,const D3D12_RENDER_TARGET_VIEW_DESC *,D3D12_CPU_DESCRIPTOR_HANDLE);
typedef void (WINAPI *MsaaClear)(void *,D3D12_CPU_DESCRIPTOR_HANDLE,const FLOAT *,UINT,const RECT *);
typedef void (WINAPI *MsaaBarrier)(void *,UINT,const D3D12_RESOURCE_BARRIER *);
typedef void (WINAPI *MsaaResolve)(void *,void *,UINT,void *,UINT,DXGI_FORMAT);
/* Xbox Device8+ allocation-info2 ABI. Use explicit fixed-width layout rather
 * than requiring recent MinGW headers. DESC1 has a 64-byte stride: the feedback
 * region starts at byte 52 (inside the tail padding of DESC). */
typedef struct {
    D3D12_RESOURCE_DIMENSION Dimension;
    UINT64 Alignment,Width;
    UINT Height;
    UINT16 DepthOrArraySize,MipLevels;
    DXGI_FORMAT Format;
    DXGI_SAMPLE_DESC SampleDesc;
    D3D12_TEXTURE_LAYOUT Layout;
    D3D12_RESOURCE_FLAGS Flags;
    UINT FeedbackWidth,FeedbackHeight,FeedbackDepth;
} RetailResourceDesc1;
typedef struct {UINT64 Offset,Alignment,SizeInBytes;} RetailAllocationInfo1;
_Static_assert(sizeof(RetailResourceDesc1)==64,"DESC1 stride");
_Static_assert(offsetof(RetailResourceDesc1,Alignment)==8 && offsetof(RetailResourceDesc1,Flags)==48 && offsetof(RetailResourceDesc1,FeedbackWidth)==52,"DESC1 offsets");
_Static_assert(sizeof(RetailAllocationInfo1)==24 && offsetof(RetailAllocationInfo1,SizeInBytes)==16,"INFO1 stride");
typedef D3D12_RESOURCE_ALLOCATION_INFO *(WINAPI *AllocInfo2)(D3D12_RESOURCE_ALLOCATION_INFO *,void *,UINT,UINT,const RetailResourceDesc1 *,RetailAllocationInfo1 *);
static RetailResourceDesc1 extend_desc(const D3D12_RESOURCE_DESC *d){
    return (RetailResourceDesc1){.Dimension=d->Dimension,.Alignment=d->Alignment,.Width=d->Width,.Height=d->Height,
        .DepthOrArraySize=d->DepthOrArraySize,.MipLevels=d->MipLevels,.Format=d->Format,.SampleDesc=d->SampleDesc,.Layout=d->Layout,.Flags=d->Flags};
}
static int info2_control(void *dev){
    D3D12_RESOURCE_DESC d[4]={
        {.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Alignment=4096,.Width=1,.Height=1,.DepthOrArraySize=1,.MipLevels=1,.Format=DXGI_FORMAT_R8G8B8A8_UNORM,.SampleDesc={1,0},.Layout=(D3D12_TEXTURE_LAYOUT)261,.Flags=(D3D12_RESOURCE_FLAGS)0x300000},
        {.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=1,.Height=1,.DepthOrArraySize=1,.MipLevels=1,.Format=DXGI_FORMAT_R8G8B8A8_UNORM,.SampleDesc={4,0},.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN,.Flags=D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET},
        {.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE3D,.Alignment=4096,.Width=1,.Height=1,.DepthOrArraySize=2,.MipLevels=1,.Format=DXGI_FORMAT_R32_FLOAT,.SampleDesc={1,0},.Layout=(D3D12_TEXTURE_LAYOUT)261,.Flags=(D3D12_RESOURCE_FLAGS)0x300000},
        {.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=65536,.Height=1,.DepthOrArraySize=1,.MipLevels=1,.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR}
    };
    RetailResourceDesc1 extended[4];RetailAllocationInfo1 expected[4];uint64_t end=0,max=1;
    AllocInfo query=METHOD(dev,25,AllocInfo);AllocInfo2 query2=METHOD(dev,108,AllocInfo2);
    for(unsigned i=0;i<4;i++){
        extended[i]=extend_desc(&d[i]);D3D12_RESOURCE_ALLOCATION_INFO one;
        CHECK(query(&one,dev,1,1,&d[i])==&one&&one.SizeInBytes!=UINT64_MAX&&one.Alignment);
        uint64_t start=(end+one.Alignment-1)&~(one.Alignment-1);expected[i]=(RetailAllocationInfo1){start,one.Alignment,one.SizeInBytes};
        end=start+one.SizeInBytes;if(max<one.Alignment)max=one.Alignment;
    }
    struct {uint64_t before[3];RetailAllocationInfo1 items[4];uint64_t after[3];} guarded;
    memset(&guarded,0xa7,sizeof(guarded));D3D12_RESOURCE_ALLOCATION_INFO aggregate,old;
    CHECK(query(&old,dev,1,4,d)==&old&&old.SizeInBytes!=UINT64_MAX);
    CHECK(query2(&aggregate,dev,1,4,extended,guarded.items)==&aggregate);
    CHECK(aggregate.SizeInBytes==((end+max-1)&~(max-1))&&aggregate.Alignment==max);
    CHECK(aggregate.SizeInBytes==old.SizeInBytes&&aggregate.Alignment==old.Alignment);
    CHECK(!memcmp(guarded.items,expected,sizeof(expected)));
    for(unsigned i=0;i<3;i++)CHECK(guarded.before[i]==UINT64_C(0xa7a7a7a7a7a7a7a7)&&guarded.after[i]==UINT64_C(0xa7a7a7a7a7a7a7a7));
    CHECK(query2(&aggregate,dev,1,4,extended,NULL)==&aggregate&&aggregate.SizeInBytes==old.SizeInBytes&&aggregate.Alignment==old.Alignment);
    /* Bad final item must not leak a partially written detail array. */
    memset(guarded.items,0x9b,sizeof(guarded.items));extended[3].FeedbackWidth=1;
    CHECK(query2(&aggregate,dev,1,4,extended,guarded.items)==&aggregate&&aggregate.SizeInBytes==UINT64_MAX&&!aggregate.Alignment);
    for(unsigned i=0;i<sizeof(guarded.items);i++)CHECK(((unsigned char *)guarded.items)[i]==0x9b);
    extended[3].FeedbackWidth=0;extended[3].Width=0;
    CHECK(query2(&aggregate,dev,1,4,extended,guarded.items)==&aggregate&&aggregate.SizeInBytes==UINT64_MAX&&!aggregate.Alignment);
    for(unsigned i=0;i<sizeof(guarded.items);i++)CHECK(((unsigned char *)guarded.items)[i]==0x9b);
    CHECK(query2(&aggregate,dev,2,4,extended,NULL)==&aggregate&&aggregate.SizeInBytes==UINT64_MAX&&!aggregate.Alignment);
    CHECK(query2(&aggregate,dev,1,0,extended,NULL)==&aggregate&&aggregate.SizeInBytes==UINT64_MAX&&!aggregate.Alignment);
    CHECK(query2(&aggregate,dev,1,257,extended,NULL)==&aggregate&&aggregate.SizeInBytes==UINT64_MAX&&!aggregate.Alignment);
    CHECK(query2(NULL,dev,1,4,extended,NULL)==NULL);
    fprintf(stderr,"V07_INFO2_CONTROL=PASS items=4 guards=48 transactional=1\n");fflush(stderr);return 0;
}

static void msaa_transition(void *list,void *r,D3D12_RESOURCE_STATES before,D3D12_RESOURCE_STATES after){
    D3D12_RESOURCE_BARRIER b={.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition={.pResource=r,.Subresource=D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,.StateBefore=before,.StateAfter=after}};
    METHOD(list,26,MsaaBarrier)(list,1,&b);
}
static int msaa_control(void *dev,SIZE_T rtv){
    D3D12_HEAP_PROPERTIES props={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
    D3D12_RESOURCE_DESC shape={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=1,.Height=1,
        .DepthOrArraySize=1,.MipLevels=1,.Format=DXGI_FORMAT_R8G8B8A8_UNORM,.SampleDesc={4,0},
        .Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN,.Flags=D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    AllocInfo query=METHOD(dev,25,AllocInfo);D3D12_RESOURCE_ALLOCATION_INFO info;
    CHECK(query(&info,dev,1,1,&shape)==&info && info.Alignment==4194304 && info.SizeInBytes>=4194304 && info.SizeInBytes!=UINT64_MAX);
    uint64_t bytes=info.SizeInBytes;
    void *src=NULL,*placed=NULL,*heap=NULL,*bad=(void *)1,*dst=NULL,*read=NULL,*alloc=NULL,*list=NULL,*q=NULL;
    CHECK(METHOD(dev,27,SmallCommitted)(dev,&props,0,&shape,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,&src)==S_OK&&src);
    D3D12_HEAP_DESC hd={.SizeInBytes=2*bytes,.Alignment=4194304,.Properties=props,.Flags=D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES};
    CHECK(METHOD(dev,28,SmallHeap)(dev,&hd,&IID_ID3D12Heap,&heap)==S_OK&&heap);
    CHECK(METHOD(dev,29,SmallPlaced)(dev,heap,0,&shape,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,&placed)==S_OK&&placed);
    CHECK(FAILED(METHOD(dev,29,SmallPlaced)(dev,heap,0,&shape,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,&bad))&&!bad);
    CHECK(FAILED(METHOD(dev,29,SmallPlaced)(dev,heap,65536,&shape,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,&bad))&&!bad);
    CHECK(!METHOD(placed,2,Release)(placed));CHECK(!METHOD(heap,2,Release)(heap));
    shape.Alignment=65536;
    CHECK(query(&info,dev,1,1,&shape)==&info);
    if(info.SizeInBytes!=UINT64_MAX){
        CHECK(info.Alignment==65536&&info.SizeInBytes>=65536&&info.SizeInBytes%65536==0);
        CHECK(METHOD(dev,27,SmallCommitted)(dev,&props,0,&shape,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&placed)==S_OK&&placed);
        CHECK(!METHOD(placed,2,Release)(placed));printf("V07_MSAA_SMALL_CONTROL=PASS\n");
    }else printf("V07_MSAA_SMALL_CONTROL=UNSUPPORTED\n");
    shape.Alignment=4096;CHECK(query(&info,dev,1,1,&shape)==&info&&info.SizeInBytes==UINT64_MAX);
    shape.Alignment=0;shape.SampleDesc.Quality=1;CHECK(query(&info,dev,1,1,&shape)==&info&&info.SizeInBytes==UINT64_MAX);
    shape.SampleDesc.Quality=0;shape.SampleDesc.Count=3;CHECK(query(&info,dev,1,1,&shape)==&info&&info.SizeInBytes==UINT64_MAX);
    shape.SampleDesc.Count=1;
    CHECK(METHOD(dev,27,SmallCommitted)(dev,&props,0,&shape,D3D12_RESOURCE_STATE_RESOLVE_DEST,NULL,&IID_ID3D12Resource,&dst)==S_OK&&dst);
    D3D12_HEAP_PROPERTIES rb=props;rb.Type=D3D12_HEAP_TYPE_READBACK;
    D3D12_RESOURCE_DESC bd={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=256,.Height=1,.DepthOrArraySize=1,.MipLevels=1,
        .SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    CHECK(METHOD(dev,27,SmallCommitted)(dev,&rb,0,&bd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&read)==S_OK&&read);
    D3D12_RENDER_TARGET_VIEW_DESC rd={.Format=shape.Format,.ViewDimension=D3D12_RTV_DIMENSION_TEXTURE2DMS};
    D3D12_CPU_DESCRIPTOR_HANDLE handle={rtv};METHOD(dev,20,MsaaRtv)(dev,src,&rd,handle);
    const UINT ld[]={D3D12_COMMAND_LIST_TYPE_DIRECT,0,1,0};D3D12_COMMAND_QUEUE_DESC qd={.Type=D3D12_COMMAND_LIST_TYPE_DIRECT};
    CHECK(METHOD(dev,8,CreateQueue)(dev,&qd,&IID_ID3D12CommandQueue,&q)==S_OK);
    CHECK(METHOD(dev,9,CreateAllocator)(dev,qd.Type,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
    CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
    const FLOAT rgba[4]={1.0f,0.0f,1.0f,1.0f};
    METHOD(list,52,MsaaClear)(list,handle,rgba,0,NULL);
    msaa_transition(list,src,D3D12_RESOURCE_STATE_RENDER_TARGET,D3D12_RESOURCE_STATE_RESOLVE_SOURCE);
    METHOD(list,19,MsaaResolve)(list,dst,0,src,0,shape.Format);
    msaa_transition(list,dst,D3D12_RESOURCE_STATE_RESOLVE_DEST,D3D12_RESOURCE_STATE_COPY_SOURCE);
    D3D12_TEXTURE_COPY_LOCATION from={.pResource=dst,.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,.SubresourceIndex=0};
    D3D12_TEXTURE_COPY_LOCATION to={.pResource=read,.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint={.Offset=0,.Footprint={.Format=shape.Format,.Width=1,.Height=1,.Depth=1,.RowPitch=256}}};
    METHOD(list,16,CopyTexture)(list,&to,0,0,0,&from,NULL);
    CHECK(METHOD(list,9,ResetAllocator)(list)==S_OK);METHOD(q,10,Execute)(q,1,&list);
    void *mapped=NULL;const D3D12_RANGE rr={0,4},empty={0,0};
    CHECK(METHOD(read,8,MapBuffer)(read,0,&rr,&mapped)==S_OK&&mapped);
    const BYTE expected[]={255,0,255,255};CHECK(!memcmp(mapped,expected,4));
    METHOD(read,9,UnmapBuffer)(read,0,&empty);
    CHECK(!METHOD(list,2,Release)(list));CHECK(!METHOD(alloc,2,Release)(alloc));CHECK(!METHOD(q,2,Release)(q));
    CHECK(!METHOD(dst,2,Release)(dst));CHECK(!METHOD(read,2,Release)(read));
    CHECK(METHOD(src,2,Release)(src)==1); /* RTV arena retains its real resource. */
    printf("V07_MSAA_RESOLVE_CONTROL=PASS samples=4 bytes=4\n");fflush(stdout);
    // Broad native color matrix: only physically supported sample/format
    // combinations are admitted; unsupported configurations remain explicit.
    const DXGI_FORMAT formats[]={DXGI_FORMAT_R16G16B16A16_FLOAT,DXGI_FORMAT_R10G10B10A2_UNORM,DXGI_FORMAT_R11G11B10_FLOAT,
        DXGI_FORMAT_R8G8B8A8_UNORM,DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,DXGI_FORMAT_R8_UNORM,DXGI_FORMAT_B8G8R8A8_UNORM,DXGI_FORMAT_B8G8R8A8_UNORM_SRGB};
    const UINT counts[]={2,4,8};unsigned supported=0;
    for(unsigned i=0;i<sizeof(formats)/sizeof(formats[0]);i++)for(unsigned j=0;j<sizeof(counts)/sizeof(counts[0]);j++){
        shape.Format=formats[i];shape.SampleDesc.Count=counts[j];
        CHECK(query(&info,dev,1,1,&shape)==&info);
        if(info.SizeInBytes==UINT64_MAX){printf("V07_MSAA_FORMAT_UNSUPPORTED format=%u samples=%u\n",(unsigned)shape.Format,shape.SampleDesc.Count);continue;}
        CHECK(info.Alignment==4194304&&info.SizeInBytes%4194304==0);
        void *r=NULL;CHECK(METHOD(dev,27,SmallCommitted)(dev,&props,0,&shape,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&r)==S_OK&&r);
        CHECK(!METHOD(r,2,Release)(r));supported++;printf("V07_MSAA_FORMAT_CONTROL=PASS format=%u samples=%u\n",(unsigned)shape.Format,shape.SampleDesc.Count);
    }
    printf("V07_MSAA_MATRIX=PASS supported=%u tested=24\n",supported);fflush(stdout);return 0;
}
static int xg_typed_control(void *dev,uint64_t limit,DXGI_FORMAT format,unsigned texel,int volume){
    D3D12_RESOURCE_DESC desc={.Dimension=volume?D3D12_RESOURCE_DIMENSION_TEXTURE3D:D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=1,.Height=1,
        .DepthOrArraySize=volume?2:1,.MipLevels=1,.Format=format,.SampleDesc={1,0},
        .Layout=(D3D12_TEXTURE_LAYOUT)261,.Flags=(D3D12_RESOURCE_FLAGS)0x00300000u};
    D3D12_HEAP_PROPERTIES props={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
    D3D12_RESOURCE_ALLOCATION_INFO info;
    AllocInfo query=METHOD(dev,25,AllocInfo);
    for(unsigned i=0;i<2;i++){
        desc.Alignment=i?4096:0;
        CHECK(query(&info,dev,1,1,&desc)==&info && info.Alignment==4096 && info.SizeInBytes==4096);
        void *r=NULL;
        CHECK(METHOD(dev,27,SmallCommitted)(dev,&props,D3D12_HEAP_FLAG_NONE,&desc,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&r)==S_OK && r);
        CHECK(!METHOD(r,2,Release)(r));
    }
    desc.Alignment=65536;
    CHECK(query(&info,dev,1,1,&desc)==&info && info.SizeInBytes==UINT64_MAX);
    desc.Alignment=4096;
    BYTE *memory=allocate_above_window(limit,65536);
    CHECK(memory);
    BYTE *source=memory+4096,*dest=memory+8192;
    memset(source,0x5a,4096);memset(dest,0xa7,4096);
    BYTE pixel[16];CHECK(texel>=1 && texel<=sizeof(pixel));
    for(unsigned i=0;i<texel;i++)pixel[i]=(BYTE)(0x12+i*17);memcpy(source,pixel,texel);
    const unsigned z1=texel<=2?4:16;BYTE second[16];
    if(volume){for(unsigned i=0;i<texel;i++)second[i]=(BYTE)(0xe7-i*13);memcpy(source+z1,second,texel);}
    void *src=NULL,*dst=NULL,*alloc=NULL,*list=NULL,*q=NULL;
    CHECK(METHOD(dev,44,PlaceBuffer)(dev,(uintptr_t)source,&desc,D3D12_RESOURCE_STATE_COPY_SOURCE,NULL,&IID_ID3D12Resource,&src)==S_OK && src);
    CHECK(METHOD(dev,44,PlaceBuffer)(dev,(uintptr_t)dest,&desc,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&dst)==S_OK && dst);
    D3D12_COMMAND_QUEUE_DESC qdesc={.Type=D3D12_COMMAND_LIST_TYPE_DIRECT};
    const UINT list_desc[]={D3D12_COMMAND_LIST_TYPE_DIRECT,0,1,0};
    CHECK(METHOD(dev,8,CreateQueue)(dev,&qdesc,&IID_ID3D12CommandQueue,&q)==S_OK);
    CHECK(METHOD(dev,9,CreateAllocator)(dev,qdesc.Type,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
    CHECK(METHOD(dev,73,CreateList)(dev,list_desc,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
    D3D12_TEXTURE_COPY_LOCATION from={.pResource=src,.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,.SubresourceIndex=0};
    D3D12_TEXTURE_COPY_LOCATION to={.pResource=dst,.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,.SubresourceIndex=0};
    METHOD(list,16,CopyTexture)(list,&to,0,0,0,&from,NULL);
    CHECK(METHOD(list,9,ResetAllocator)(list)==S_OK);
    METHOD(q,10,Execute)(q,1,&list);
    CHECK(!memcmp(dest,pixel,texel)&&!memcmp(source,pixel,texel));
    if(volume)CHECK(!memcmp(dest+z1,second,texel)&&!memcmp(source+z1,second,texel));
    for(unsigned i=texel;i<4096;i++)if(!volume||i<z1||i>=z1+texel)CHECK(dest[i]==0xa7 && source[i]==0x5a);
    CHECK(!METHOD(list,2,Release)(list));CHECK(!METHOD(alloc,2,Release)(alloc));CHECK(!METHOD(q,2,Release)(q));
    CHECK(!METHOD(dst,2,Release)(dst));CHECK(!METHOD(src,2,Release)(src));CHECK(VirtualFree(memory,0,MEM_RELEASE));
    if(!volume&&format==DXGI_FORMAT_R8G8B8A8_UNORM)printf("V07_XG_RGBA_CONTROL=PASS pixel_bytes=4 padding_bytes=4092\n");
    if(volume)printf("V07_VOLUME_TRANSFER_CONTROL=PASS format=%u voxels=2 padding=%u\n",(unsigned)format,4096-2*texel);
    else printf("V07_TYPED_XG_CONTROL=PASS format=%u texel=%u padding=%u\n",(unsigned)format,texel,4096-texel);
    fflush(stdout);
    return 0;
}
int main(void){
    setvbuf(stdout,NULL,_IONBF,0);
    HMODULE library=LoadLibraryW(L"d3d12_xs.dll");
    CHECK(library);
    Factory create=(Factory)(Slot)GetProcAddress(library,"D3D12XboxCreateDevice");
    CHECK(create);
    typedef HRESULT (WINAPI *ConfigureVm)(void *);
    ConfigureVm configure=(ConfigureVm)(Slot)GetProcAddress(library,"D3D12ConfigureVirtualMemoryX");
    uint32_t vm[8]={0,1};
    CHECK(configure && configure(vm)==(HRESULT)0x10000000);
    uint64_t limit;
    memcpy(&limit,vm+6,sizeof(limit));
    CHECK(limit>0 && limit<=UINT64_C(0x10000000000));
    uint32_t params[18]={[0]=0x20004,[2]=0x100000,[9]=1,[10]=1,[15]=0x20};
    void *dev=(void *)1;
    params[17]=1;
    CHECK(create(NULL,params,&device11,&dev)==E_NOTIMPL && !dev);
    params[17]=0;
    CHECK(create(NULL,params,&IID_ID3D12Resource,&dev)==E_NOINTERFACE && !dev);
    CHECK(create(NULL,params,&device11,&dev)==S_OK && dev);
    for(unsigned i=0;i<sizeof(typed_cases)/sizeof(typed_cases[0]);i++){
        CHECK(!small_typed_control(dev,(DXGI_FORMAT)typed_cases[i].dxgi));
        CHECK(!xg_typed_control(dev,limit,(DXGI_FORMAT)typed_cases[i].dxgi,typed_cases[i].texel,0));
        CHECK(!xg_typed_control(dev,limit,(DXGI_FORMAT)typed_cases[i].dxgi,typed_cases[i].texel,1));
    }
    printf("V07_TYPED_ALLOCATION_TRANSFER_MATRIX=PASS formats=%u\n",(unsigned)(sizeof(typed_cases)/sizeof(typed_cases[0])));
    printf("V07_VOLUME_TRANSFER_MATRIX=PASS formats=%u\n",(unsigned)(sizeof(typed_cases)/sizeof(typed_cases[0])));fflush(stdout);
    D3D12_HEAP_PROPERTIES heap={0};
    CHECK(METHOD(dev,26,Properties)(&heap,dev,1,D3D12_HEAP_TYPE_DEFAULT)==&heap);
    CHECK(heap.Type==D3D12_HEAP_TYPE_CUSTOM && heap.MemoryPoolPreference==D3D12_MEMORY_POOL_L1);
    void *queue=NULL,*fence=NULL,*parent=NULL;
    D3D12_COMMAND_QUEUE_DESC desc={.Type=D3D12_COMMAND_LIST_TYPE_COPY};
    CHECK(METHOD(dev,8,CreateQueue)(dev,&desc,&IID_ID3D12CommandQueue,&queue)==S_OK && queue);
    D3D12_COMMAND_LIST_TYPE inline_type;
    memcpy(&inline_type,(unsigned char *)queue+0x10,sizeof(inline_type));
    CHECK(inline_type==desc.Type);
    CHECK(METHOD(queue,7,Query)(queue,&device11,&parent)==S_OK && parent==dev);
    METHOD(parent,2,Release)(parent);
    CHECK(METHOD(dev,36,CreateFence)(dev,0,D3D12_FENCE_FLAG_SHARED,&IID_ID3D12Fence,&fence)==S_OK && fence);
    uint64_t value=UINT64_C(0x100000007);
    CHECK(METHOD(queue,16,QueueFence)(queue,fence,value)==S_OK);
    CHECK(METHOD(fence,8,Completed)(fence)==value);
    CHECK(METHOD(queue,17,QueueFence)(queue,fence,value)==S_OK);
    ComputeQueue create_compute=METHOD(dev,48,ComputeQueue);
    void *queues[4]={0};
    uint32_t words[4]={D3D12_COMMAND_LIST_TYPE_COMPUTE,1,0,0};
    void *invalid=(void *)1;
    CHECK(create_compute(dev,words,&IID_ID3D12CommandQueue,&invalid)==E_NOTIMPL && !invalid);
    words[1]=0;
    CHECK(create_compute(dev,NULL,&IID_ID3D12CommandQueue,&invalid)==E_INVALIDARG && !invalid);
    CHECK(create_compute(dev,words,&IID_ID3D12Fence,&invalid)==E_NOINTERFACE && !invalid);
    for (unsigned i=0;i<4;i++) {
        words[2]=(i+1)%4;
        words[3]=(i==3);
        CHECK(create_compute(dev,words,&IID_ID3D12CommandQueue,&queues[i])==S_OK && queues[i]);
        for (unsigned j=0;j<i;j++) CHECK(queues[j]!=queues[i]);
        memcpy(&inline_type,(unsigned char *)queues[i]+0x10,sizeof(inline_type));
        CHECK(inline_type==D3D12_COMMAND_LIST_TYPE_COMPUTE);
        CHECK(METHOD(queues[i],7,Query)(queues[i],&device11,&parent)==S_OK && parent==dev);
        METHOD(parent,2,Release)(parent);
        CHECK(METHOD(queues[i],16,QueueFence)(queues[i],fence,++value)==S_OK);
        CHECK(METHOD(fence,8,Completed)(fence)==value);
    }
    HANDLE event=CreateEventW(NULL,FALSE,FALSE,NULL);
    CHECK(event);
    CHECK(METHOD(fence,9,FenceEvent)(fence,value+2,event)==S_OK);
    CHECK(METHOD(queue,17,QueueFence)(queue,fence,value+1)==S_OK);
    CHECK(METHOD(queue,16,QueueFence)(queue,fence,value+2)==S_OK);
    CHECK(METHOD(fence,8,Completed)(fence)==value);
    CHECK(WaitForSingleObject(event,0)==WAIT_TIMEOUT);
    /* The deferred FIFO owns the core after the last retail reference. */
    CHECK(!METHOD(queue,2,Release)(queue));
    CHECK(METHOD(queues[0],16,QueueFence)(queues[0],fence,value+1)==S_OK);
    CHECK(WaitForSingleObject(event,5000)==WAIT_OBJECT_0);
    CHECK(METHOD(fence,8,Completed)(fence)==value+2);
    CloseHandle(event);
    void *allocator=NULL;
    CHECK(METHOD(dev,9,CreateAllocator)(dev,D3D12_COMMAND_LIST_TYPE_DIRECT,
                                        &IID_ID3D12CommandAllocator,&allocator)==S_OK && allocator);
    CHECK(METHOD(allocator,8,ResetAllocator)(allocator)==S_OK);
    void *list=NULL,*direct=NULL;
    const UINT list_desc[]={D3D12_COMMAND_LIST_TYPE_DIRECT,2,1,0};
    CHECK(METHOD(dev,73,CreateList)(dev,list_desc,allocator,NULL,&list6,&list)==S_OK && list);
    uint64_t cursor,end;
    memcpy(&cursor,(char *)list+0x18,8);
    memcpy(&end,(char *)list+0x30,8);
    CHECK(cursor==0 && end==0);
    METHOD(list,132,CacheBarrier)(list,0x700000,0,0,UINT64_C(0xffffffffff00));
    METHOD(list,131,CacheBarrier)(list,0xc3c0,0x80020000,0,UINT64_C(0xffffffffff00));
    CHECK(METHOD(list,9,ResetAllocator)(list)==S_OK);
    desc.Type=D3D12_COMMAND_LIST_TYPE_DIRECT;
    CHECK(METHOD(dev,8,CreateQueue)(dev,&desc,&IID_ID3D12CommandQueue,&direct)==S_OK);
    METHOD(direct,10,Execute)(direct,1,&list);
    CHECK(!METHOD(list,2,Release)(list));
    CHECK(!METHOD(direct,2,Release)(direct));
    CHECK(!METHOD(allocator,2,Release)(allocator));
    for (unsigned k=0;k<2;k++){
        UINT kind=k?D3D12_COMMAND_LIST_TYPE_COMPUTE:D3D12_COMMAND_LIST_TYPE_DIRECT;
        const UINT pool_desc[]={kind,6,1,0};
        CHECK(METHOD(dev,9,CreateAllocator)(dev,kind,&IID_ID3D12CommandAllocator,&allocator)==S_OK);
        CHECK(METHOD(dev,73,CreateList)(dev,pool_desc,allocator,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
        CHECK(METHOD(list,9,ResetAllocator)(list)==S_OK);
        CHECK(!METHOD(list,2,Release)(list));
        CHECK(!METHOD(allocator,2,Release)(allocator));
    }
    FrameInterval interval=METHOD(dev,78,FrameInterval);
    FrameSchedule schedule=METHOD(dev,79,FrameSchedule);
    FrameWait wait=METHOD(dev,80,FrameWait);
    CHECK(schedule(dev,0,0,NULL,0)==E_INVALIDARG);
    CHECK(interval(dev,NULL,16667,0,0)==E_INVALIDARG);
    CHECK(interval(dev,NULL,16667,1,0)==S_OK);
    CHECK(schedule(dev,0,0,NULL,0)==S_OK);
    CHECK(schedule(dev,2,0,NULL,0)==S_OK);
    uint64_t token=0,next=0,retry=0;
    CHECK(wait(dev,0,2000,NULL,0,&token)==S_OK && token);
    CHECK(wait(dev,2,0,NULL,0,&token)==S_FALSE);
    CHECK(wait(dev,0,0,NULL,2,&next)==S_FALSE && next>token);
    CHECK(wait(dev,0,0,NULL,2,&retry)==S_FALSE && retry==next);
    Increment increment=METHOD(dev,15,Increment);
    for (unsigned kind=0;kind<D3D12_DESCRIPTOR_HEAP_TYPE_NUM_TYPES;kind++)
        CHECK(increment(dev,(D3D12_DESCRIPTOR_HEAP_TYPE)kind)==32);
    CHECK(increment(dev,D3D12_DESCRIPTOR_HEAP_TYPE_NUM_TYPES)==0);
    CHECK(!descriptor_arena_control(dev,limit));
    CHECK(!placed_buffer_control(dev,limit));
    for (unsigned i=0;i<4;i++) CHECK(!METHOD(queues[i],2,Release)(queues[i]));
    CHECK(!METHOD(fence,2,Release)(fence));
    CHECK(!METHOD(dev,2,Release)(dev));
    FreeLibrary(library);
    puts("V07 retail addressed raw SRV and UAV passed");
    return 0;
}

static int attachment_control(void *dev){
    D3D12_HEAP_PROPERTIES props={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
    D3D12_RESOURCE_DESC desc={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=1,.Height=1,.DepthOrArraySize=1,.MipLevels=1,
        .Format=DXGI_FORMAT_R8G8B8A8_UNORM,.SampleDesc={4,0},.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN,.Flags=D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    D3D12_RESOURCE_ALLOCATION_INFO info;
    AllocInfo query=METHOD(dev,25,AllocInfo);PlaceBuffer place=METHOD(dev,133,PlaceBuffer);
    CHECK(query(&info,dev,1,1,&desc)==&info&&info.Alignment==4194304&&info.SizeInBytes!=UINT64_MAX&&info.SizeInBytes<=4194304);
    BYTE *mem=VirtualAlloc(NULL,3*4194304,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);CHECK(mem);
    uint64_t address=((uint64_t)(uintptr_t)mem+4194303)&~UINT64_C(4194303);
    void *r=NULL,*bad=(void *)1;
    CHECK(place(dev,address,&desc,6,NULL,&IID_ID3D12Resource,&r)==S_OK&&r);
    CHECK(METHOD(r,11,Completed)(r)==address);
    CHECK(FAILED(place(dev,address,&desc,6,NULL,&IID_ID3D12Resource,&bad))&&!bad);
    CHECK(!METHOD(r,2,Release)(r));
    CHECK(place(dev,address,&desc,2,NULL,&IID_ID3D12Resource,&r)==S_OK&&r);
    CHECK(!METHOD(r,2,Release)(r));
    printf("V07_ADDRESS_MSAA_CONTROL=PASS samples=4\n");fflush(stdout);
    const unsigned formats[]={19,20,39,40,44,45,53,55};const unsigned counts[]={1,2,4,8};unsigned supported=0;
    for(unsigned i=0;i<8;i++)for(unsigned j=0;j<4;j++){
        desc.Format=(DXGI_FORMAT)formats[i];desc.SampleDesc.Count=counts[j];desc.Flags=D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
        CHECK(query(&info,dev,1,1,&desc)==&info);
        if(info.SizeInBytes==UINT64_MAX){printf("V07_DEPTH_UNSUPPORTED format=%u samples=%u\n",formats[i],counts[j]);continue;}
        CHECK(info.Alignment==(counts[j]==1?65536:4194304)&&info.SizeInBytes%info.Alignment==0);
        CHECK(METHOD(dev,27,SmallCommitted)(dev,&props,0,&desc,D3D12_RESOURCE_STATE_DEPTH_WRITE,NULL,&IID_ID3D12Resource,&r)==S_OK&&r);
        CHECK(!METHOD(r,2,Release)(r));supported++;printf("V07_DEPTH_CONTROL=PASS format=%u samples=%u\n",formats[i],counts[j]);
    }
    desc.Format=(DXGI_FORMAT)19;desc.SampleDesc.Count=4;
    CHECK(query(&info,dev,1,1,&desc)==&info&&info.Alignment==4194304&&info.SizeInBytes==4194304);
    CHECK(place(dev,address,&desc,4,NULL,&IID_ID3D12Resource,&r)==S_OK&&r);CHECK(!METHOD(r,2,Release)(r));
    CHECK(place(dev,address,&desc,6,NULL,&IID_ID3D12Resource,&r)==S_OK&&r);CHECK(!METHOD(r,2,Release)(r));
    CHECK(VirtualFree(mem,0,MEM_RELEASE));
    printf("V07_DEPTH_MATRIX=PASS supported=%u tested=32\n",supported);fflush(stdout);return 0;
}

typedef void (WINAPI *WriteDsv)(void *,void *,const D3D12_DEPTH_STENCIL_VIEW_DESC *,D3D12_CPU_DESCRIPTOR_HANDLE);
static int native_view_control(void *dev){
    D3D12_HEAP_PROPERTIES props={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
    D3D12_RESOURCE_DESC d={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=1,.Height=1,.DepthOrArraySize=1,.MipLevels=1,.Format=DXGI_FORMAT_R8G8B8A8_UNORM,.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN,.Flags=(D3D12_RESOURCE_FLAGS)0x00300000u};
    D3D12_CPU_DESCRIPTOR_HANDLE h={(SIZE_T)arenas[0]+32*64},copy={h.ptr+32};
    uint32_t key[8];void *r=NULL;
    for(unsigned i=0;i<sizeof(typed_cases)/sizeof(typed_cases[0]);i++){
        d.Format=(DXGI_FORMAT)typed_cases[i].dxgi;
        CHECK(METHOD(dev,27,SmallCommitted)(dev,&props,0,&d,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&r)==S_OK&&r);
        memset((void *)(h.ptr-32),0xa5,128);
        METHOD(dev,18,WriteSrv)(dev,r,NULL,h);memcpy(key,(void *)h.ptr,32);CHECK(key[0]&&key[3]>>28==9&&((key[1]>>20)&511)==typed_cases[i].gfx);
        METHOD(dev,18,WriteSrv)(dev,r,NULL,h);CHECK(!memcmp(key,(void *)h.ptr,32));
        METHOD(dev,24,CopySimple)(dev,1,copy,h,D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);CHECK(!memcmp(key,(void *)copy.ptr,32));
        for(unsigned j=0;j<32;j++)CHECK(((BYTE *)(h.ptr-32))[j]==0xa5&&((BYTE *)h.ptr)[64+j]==0xa5);
        CHECK(!METHOD(r,2,Release)(r));
        printf("V07_NATIVE_TYPED_VIEW_CONTROL=PASS format=%u\n",(unsigned)d.Format);
    }
    d.Format=DXGI_FORMAT_R8G8B8A8_UNORM;d.Flags=D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;d.SampleDesc.Count=4;
    CHECK(METHOD(dev,27,SmallCommitted)(dev,&props,0,&d,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&r)==S_OK&&r);
    METHOD(dev,18,WriteSrv)(dev,r,NULL,h);memcpy(key,(void *)h.ptr,32);CHECK(key[0]&&key[3]>>28==14&&((key[3]>>16)&15)==2);
    D3D12_SHADER_RESOURCE_VIEW_DESC srv={.Format=d.Format,.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE2DMSARRAY,.Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,.Texture2DMSArray={.ArraySize=1}};
    METHOD(dev,18,WriteSrv)(dev,r,&srv,copy);CHECK(((uint32_t *)copy.ptr)[3]>>28==15&&memcmp(key,(void *)copy.ptr,32));
    CHECK(!METHOD(r,2,Release)(r));
    BYTE *mem=VirtualAlloc(NULL,3*4194304,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);CHECK(mem);
    uint64_t address=((uint64_t)(uintptr_t)mem+4194303)&~UINT64_C(4194303);
    CHECK(METHOD(dev,133,PlaceBuffer)(dev,address,&d,6,NULL,&IID_ID3D12Resource,&r)==S_OK&&r);
    srv.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE2DMS;
    METHOD(dev,18,WriteSrv)(dev,r,&srv,h);memcpy(key,(void *)h.ptr,32);CHECK(key[0]&&key[3]>>28==14&&((key[3]>>16)&15)==2);
    METHOD(dev,24,CopySimple)(dev,1,copy,h,D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);CHECK(!memcmp(key,(void *)copy.ptr,32));
    CHECK(!METHOD(r,2,Release)(r));CHECK(VirtualFree(mem,0,MEM_RELEASE));
    printf("V07_NATIVE_ADDRESS_MSAA_VIEW_CONTROL=PASS samples=4\n");
    printf("V07_NATIVE_MSAA_VIEW_CONTROL=PASS samples=4\n");
    d.SampleDesc.Count=1;d.Flags=D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    CHECK(METHOD(dev,27,SmallCommitted)(dev,&props,0,&d,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&r)==S_OK&&r);
    D3D12_UNORDERED_ACCESS_VIEW_DESC uav={.Format=d.Format,.ViewDimension=D3D12_UAV_DIMENSION_TEXTURE2D};
    METHOD(dev,19,WriteUav)(dev,r,NULL,&uav,h);memcpy(key,(void *)h.ptr,32);CHECK(key[0]&&key[3]>>28==9);
    METHOD(dev,24,CopySimple)(dev,1,copy,h,D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);CHECK(!memcmp(key,(void *)copy.ptr,32));
    CHECK(!METHOD(r,2,Release)(r));printf("V07_NATIVE_STORAGE_VIEW_CONTROL=PASS\n");
    // Genuine 3D VkImage view with two voxels, not a 2D array stand-in.
    d.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE3D;d.DepthOrArraySize=2;d.SampleDesc.Count=1;d.Layout=(D3D12_TEXTURE_LAYOUT)261;d.Flags=(D3D12_RESOURCE_FLAGS)0x00300000u;
    CHECK(METHOD(dev,27,SmallCommitted)(dev,&props,0,&d,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&r)==S_OK&&r);
    METHOD(dev,18,WriteSrv)(dev,r,NULL,h);memcpy(key,(void *)h.ptr,32);CHECK(key[0]&&key[3]>>28==10&&key[4]==1);CHECK(!METHOD(r,2,Release)(r));
    printf("V07_NATIVE_VOLUME_VIEW_CONTROL=PASS depth=2\n");
    // D32S8 depth/stencil aspects, 4x MSAA. DSV registry retains references
    // on descriptor copies; the heap releases these after all controls.
    d.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D;d.DepthOrArraySize=1;d.SampleDesc.Count=4;d.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN;d.Flags=D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;d.Format=(DXGI_FORMAT)19;
    CHECK(METHOD(dev,27,SmallCommitted)(dev,&props,0,&d,D3D12_RESOURCE_STATE_DEPTH_WRITE,NULL,&IID_ID3D12Resource,&r)==S_OK&&r);
    srv=(D3D12_SHADER_RESOURCE_VIEW_DESC){.Format=(DXGI_FORMAT)21,.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE2DMS,.Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING};
    METHOD(dev,18,WriteSrv)(dev,r,&srv,h);memcpy(key,(void *)h.ptr,32);CHECK(key[0]&&key[3]>>28==14);
    srv.Format=(DXGI_FORMAT)22;METHOD(dev,18,WriteSrv)(dev,r,&srv,copy);CHECK(((uint32_t *)copy.ptr)[0]==key[0]&&memcmp(key,(void *)copy.ptr,32));
    D3D12_CPU_DESCRIPTOR_HANDLE dsv={(SIZE_T)arenas[4]+32*8},dc={dsv.ptr+32};
    D3D12_DEPTH_STENCIL_VIEW_DESC ds={.Format=(DXGI_FORMAT)20,.ViewDimension=D3D12_DSV_DIMENSION_TEXTURE2DMS,.Flags=D3D12_DSV_FLAG_READ_ONLY_DEPTH};
    METHOD(dev,21,WriteDsv)(dev,r,&ds,dsv);METHOD(dev,24,CopySimple)(dev,1,dc,dsv,D3D12_DESCRIPTOR_HEAP_TYPE_DSV);
    CHECK(METHOD(r,2,Release)(r)==2);printf("V07_NATIVE_DEPTH_VIEW_CONTROL=PASS aspects=2 refs=2\n");
    // Prior rejected R8 native small allocation: require honest driver result.
    d=(D3D12_RESOURCE_DESC){.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Alignment=4096,.Width=256,.Height=128,.DepthOrArraySize=1,.MipLevels=1,.Format=DXGI_FORMAT_R8_UNORM,.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN,.Flags=(D3D12_RESOURCE_FLAGS)0x00300000u};
    D3D12_RESOURCE_ALLOCATION_INFO info;CHECK(METHOD(dev,25,AllocInfo)(&info,dev,1,1,&d)==&info);
    if(info.SizeInBytes==UINT64_MAX)printf("V07_NATIVE_R8_SMALL_CONTROL=UNSUPPORTED\n");
    else{CHECK(info.Alignment==4096&&info.SizeInBytes>=32768&&info.SizeInBytes%4096==0);CHECK(METHOD(dev,27,SmallCommitted)(dev,&props,0,&d,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&r)==S_OK&&r);CHECK(!METHOD(r,2,Release)(r));printf("V07_NATIVE_R8_SMALL_CONTROL=PASS bytes=%llu\n",(unsigned long long)info.SizeInBytes);}
    fflush(stdout);return 0;
}

/* Every cube face contains an independent texel. CopyResource is deliberately
 * used rather than CopyTextureRegion, which addresses one D3D subresource. */
typedef void (WINAPI *CopyResource)(void *,void *,void *);
static int cube_array_control(void *dev,uint64_t limit){
    BYTE *memory=allocate_above_window(limit,65536);CHECK(memory);
    D3D12_HEAP_PROPERTIES props={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
    D3D12_CPU_DESCRIPTOR_HANDLE h={(SIZE_T)arenas[0]+32*64},other={h.ptr+32};
    for(unsigned i=0;i<sizeof(typed_cases)/sizeof(typed_cases[0]);i++){
        D3D12_RESOURCE_DESC d={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=1,.Height=1,.DepthOrArraySize=12,.MipLevels=1,.Format=(DXGI_FORMAT)typed_cases[i].dxgi,.SampleDesc={1,0},.Layout=(D3D12_TEXTURE_LAYOUT)261,.Flags=(D3D12_RESOURCE_FLAGS)0x00300000u,.Alignment=4096};
        D3D12_RESOURCE_ALLOCATION_INFO info;CHECK(METHOD(dev,25,AllocInfo)(&info,dev,1,1,&d)==&info&&info.SizeInBytes==49152&&info.Alignment==4096);
        void *r=NULL;CHECK(METHOD(dev,27,SmallCommitted)(dev,&props,0,&d,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&r)==S_OK&&r);
        D3D12_SHADER_RESOURCE_VIEW_DESC srv={.Format=d.Format,.ViewDimension=D3D12_SRV_DIMENSION_TEXTURECUBEARRAY,.Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,.TextureCubeArray={.MipLevels=1,.NumCubes=2}};
        AddressSrv address={.view=srv,.address=(uintptr_t)memory};
        uint32_t full[8],sub[8];METHOD(dev,18,WriteSrv)(dev,r,&srv,h);memcpy(full,(void *)h.ptr,32);CHECK(full[0]&&full[3]>>28==11&&full[4]==11);
        METHOD(dev,70,WriteAddressSrv)(dev,&d,&address,other);CHECK(((uint32_t *)other.ptr)[3]>>28==11&&((uint32_t *)other.ptr)[4]==11);
        srv.TextureCubeArray.First2DArrayFace=6;srv.TextureCubeArray.NumCubes=1;address.view=srv;
        METHOD(dev,18,WriteSrv)(dev,r,&srv,h);memcpy(sub,(void *)h.ptr,32);CHECK(sub[0]==full[0]&&sub[4]==((6u<<16)|11u)&&memcmp(sub,full,32));
        METHOD(dev,70,WriteAddressSrv)(dev,&d,&address,other);CHECK(((uint32_t *)other.ptr)[4]==((6u<<16)|11u));
        METHOD(dev,24,CopySimple)(dev,1,other,h,D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);CHECK(!memcmp((void *)other.ptr,sub,32));
        srv.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE2DARRAY;memset(&srv.Texture2DArray,0,sizeof(srv.Texture2DArray));srv.Texture2DArray.MipLevels=1;srv.Texture2DArray.FirstArraySlice=2;srv.Texture2DArray.ArraySize=3;address.view=srv;
        METHOD(dev,18,WriteSrv)(dev,r,&srv,h);CHECK(((uint32_t *)h.ptr)[3]>>28==13&&((uint32_t *)h.ptr)[4]==((2u<<16)|4u));
        METHOD(dev,70,WriteAddressSrv)(dev,&d,&address,other);CHECK(((uint32_t *)other.ptr)[4]==((2u<<16)|4u));
        CHECK(!METHOD(r,2,Release)(r));printf("V07_CUBE_ARRAY_CONTROL=PASS format=%u ranges=3\n",(UINT)d.Format);fflush(stdout);
    }
    CHECK(VirtualFree(memory,0,MEM_RELEASE));printf("V07_CUBE_ARRAY_MATRIX=PASS formats=37\n");fflush(stdout);return 0;
}
static int array_control(void *dev,uint64_t limit){
    const unsigned layers=6,bytes=6*4096;
    BYTE *memory=allocate_above_window(limit,65536);CHECK(memory);
    BYTE *source=memory,*dest=memory+bytes;
    D3D12_HEAP_PROPERTIES props={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
    D3D12_CPU_DESCRIPTOR_HANDLE h={(SIZE_T)arenas[0]+32*64},other={h.ptr+32};
    uint32_t key[8];AllocInfo query=METHOD(dev,25,AllocInfo);unsigned small=0;
    for(unsigned i=0;i<sizeof(typed_cases)/sizeof(typed_cases[0]);i++){
        D3D12_RESOURCE_DESC d={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=1,.Height=1,.DepthOrArraySize=layers,.MipLevels=1,.Format=(DXGI_FORMAT)typed_cases[i].dxgi,.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN,.Flags=(D3D12_RESOURCE_FLAGS)0x00300000u};
        D3D12_RESOURCE_ALLOCATION_INFO info;
        CHECK(query(&info,dev,1,1,&d)==&info&&info.SizeInBytes!=UINT64_MAX&&info.Alignment>=65536);
        void *r=NULL;
        CHECK(METHOD(dev,27,SmallCommitted)(dev,&props,0,&d,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&r)==S_OK&&r);
        METHOD(dev,18,WriteSrv)(dev,r,NULL,h);memcpy(key,(void *)h.ptr,32);CHECK(key[0]&&key[3]>>28==13&&key[4]==5);
        D3D12_SHADER_RESOURCE_VIEW_DESC srv={.Format=d.Format,.ViewDimension=D3D12_SRV_DIMENSION_TEXTURECUBE,.Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,.TextureCube={.MipLevels=1}};
        METHOD(dev,18,WriteSrv)(dev,r,&srv,other);CHECK(((uint32_t *)other.ptr)[0]==key[0]&&((uint32_t *)other.ptr)[3]>>28==11&&((uint32_t *)other.ptr)[4]==5);
        CHECK(memcmp(key,(void *)other.ptr,32));METHOD(dev,24,CopySimple)(dev,1,h,other,D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);CHECK(!memcmp((void *)h.ptr,(void *)other.ptr,32));
        CHECK(!METHOD(r,2,Release)(r));
        d.Alignment=4096;CHECK(query(&info,dev,1,1,&d)==&info);
        if(info.SizeInBytes!=UINT64_MAX){
            CHECK(info.Alignment==4096&&info.SizeInBytes%4096==0);
            CHECK(METHOD(dev,27,SmallCommitted)(dev,&props,0,&d,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&r)==S_OK&&r);CHECK(!METHOD(r,2,Release)(r));small++;
            if(d.Format==DXGI_FORMAT_R8G8B8A8_UNORM){
                D3D12_HEAP_DESC hd={.SizeInBytes=(info.SizeInBytes+4096+65535)&~UINT64_C(65535),.Properties=props,.Flags=D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES};
                void *heap=NULL,*p=NULL,*bad=(void *)1;CHECK(METHOD(dev,28,SmallHeap)(dev,&hd,&IID_ID3D12Heap,&heap)==S_OK&&heap);
                CHECK(METHOD(dev,29,SmallPlaced)(dev,heap,4096,&d,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&p)==S_OK&&p);
                CHECK(FAILED(METHOD(dev,29,SmallPlaced)(dev,heap,4096,&d,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&bad))&&!bad);
                CHECK(!METHOD(p,2,Release)(p));CHECK(!METHOD(heap,2,Release)(heap));printf("V07_ARRAY_SMALL_PLACED_CONTROL=PASS\n");
            }
        }else{printf("V07_ARRAY_SMALL_UNSUPPORTED format=%u\n",(UINT)d.Format);}
        d.Layout=(D3D12_TEXTURE_LAYOUT)261;
        for(unsigned a=0;a<2;a++){d.Alignment=a?4096:0;CHECK(query(&info,dev,1,1,&d)==&info&&info.Alignment==4096&&info.SizeInBytes==bytes);}
        CHECK(METHOD(dev,27,SmallCommitted)(dev,&props,0,&d,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&r)==S_OK&&r);CHECK(!METHOD(r,2,Release)(r));
        AddressSrv address={.view=srv,.address=(uintptr_t)source};METHOD(dev,70,WriteAddressSrv)(dev,&d,&address,h);memcpy(key,(void *)h.ptr,32);
        CHECK(key[0]==(uint32_t)((uintptr_t)source>>8)&&key[3]>>28==11&&key[4]==5&&((key[1]>>20)&511)==typed_cases[i].gfx);
        address.view.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE2DARRAY;memset(&address.view.Texture2DArray,0,sizeof(address.view.Texture2DArray));address.view.Texture2DArray.MipLevels=1;address.view.Texture2DArray.ArraySize=layers;
        METHOD(dev,70,WriteAddressSrv)(dev,&d,&address,other);CHECK(((uint32_t *)other.ptr)[3]>>28==13&&((uint32_t *)other.ptr)[4]==5);
        memset(source,0x5a,bytes);memset(dest,0xa7,bytes);
        const unsigned texel=typed_cases[i].texel;
        for(unsigned layer=0;layer<layers;layer++)for(unsigned j=0;j<texel;j++)source[layer*4096+j]=(BYTE)(layer*29+j*17+1);
        void *src=NULL,*dst=NULL,*alloc=NULL,*list=NULL,*q=NULL;
        CHECK(METHOD(dev,44,PlaceBuffer)(dev,(uintptr_t)source,&d,D3D12_RESOURCE_STATE_COPY_SOURCE,NULL,&IID_ID3D12Resource,&src)==S_OK&&src);
        CHECK(METHOD(dev,44,PlaceBuffer)(dev,(uintptr_t)dest,&d,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&dst)==S_OK&&dst);
        D3D12_COMMAND_QUEUE_DESC qd={.Type=D3D12_COMMAND_LIST_TYPE_DIRECT};const UINT ld[]={D3D12_COMMAND_LIST_TYPE_DIRECT,0,1,0};
        CHECK(METHOD(dev,8,CreateQueue)(dev,&qd,&IID_ID3D12CommandQueue,&q)==S_OK);CHECK(METHOD(dev,9,CreateAllocator)(dev,qd.Type,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
        CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
        METHOD(list,17,CopyResource)(list,dst,src);CHECK(METHOD(list,9,ResetAllocator)(list)==S_OK);METHOD(q,10,Execute)(q,1,&list);
        for(unsigned layer=0;layer<layers;layer++)for(unsigned j=0;j<4096;j++){
            BYTE expected=j<texel?(BYTE)(layer*29+j*17+1):0xa7;
            CHECK(dest[layer*4096+j]==expected);CHECK(source[layer*4096+j]==(j<texel?expected:0x5a));
        }
        CHECK(!METHOD(list,2,Release)(list));CHECK(!METHOD(alloc,2,Release)(alloc));CHECK(!METHOD(q,2,Release)(q));CHECK(!METHOD(dst,2,Release)(dst));CHECK(!METHOD(src,2,Release)(src));
        printf("V07_ARRAY_CONTROL=PASS format=%u layers=6 padding=%u\n",(UINT)d.Format,bytes-layers*texel);fflush(stdout);
    }
    CHECK(VirtualFree(memory,0,MEM_RELEASE));printf("V07_ARRAY_MATRIX=PASS formats=37 small=%u\n",small);fflush(stdout);return 0;
}

static int line_roundtrip(void *dev,unsigned which,int exact){
    const UINT texel=typed_cases[which].texel;
    D3D12_RESOURCE_DESC d={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE1D,.Width=exact?256:37,.Height=1,
        .DepthOrArraySize=exact?1:2,.MipLevels=exact?1:3,.Format=(DXGI_FORMAT)typed_cases[which].dxgi,
        .SampleDesc={1,0},.Flags=(D3D12_RESOURCE_FLAGS)0x00300000u};
    D3D12_HEAP_PROPERTIES props={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
    D3D12_RESOURCE_ALLOCATION_INFO info,detail_total;
    AllocInfo query=METHOD(dev,25,AllocInfo);
    CHECK(query(&info,dev,1,1,&d)==&info);
    if(info.SizeInBytes==UINT64_MAX){
        fprintf(stderr,"V07_1D_NATIVE_UNSUPPORTED format=%u width=%llu layers=%u mips=%u\n",
            (UINT)d.Format,(unsigned long long)d.Width,d.DepthOrArraySize,d.MipLevels);return 1;
    }
    CHECK(info.Alignment>=65536);
    void *src=NULL,*dst=NULL,*heap=NULL;
    CHECK(METHOD(dev,27,SmallCommitted)(dev,&props,0,&d,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&src)==S_OK&&src);
    if(exact){
        d.Alignment=4096;
        CHECK(query(&info,dev,1,1,&d)==&info&&info.Alignment==4096&&info.SizeInBytes!=UINT64_MAX&&info.SizeInBytes%4096==0);
    }
    RetailAllocationInfo1 detail;RetailResourceDesc1 extended=extend_desc(&d);
    CHECK(METHOD(dev,108,AllocInfo2)(&detail_total,dev,1,1,&extended,&detail)==&detail_total);
    CHECK(detail.Offset==0&&detail.Alignment==info.Alignment&&detail.SizeInBytes==info.SizeInBytes&&detail_total.SizeInBytes==info.SizeInBytes);
    D3D12_HEAP_DESC hd={.SizeInBytes=(info.SizeInBytes+info.Alignment+65535)&~UINT64_C(65535),.Properties=props,.Flags=D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES};
    CHECK(METHOD(dev,28,SmallHeap)(dev,&hd,&IID_ID3D12Heap,&heap)==S_OK&&heap);
    CHECK(METHOD(dev,29,SmallPlaced)(dev,heap,info.Alignment,&d,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&dst)==S_OK&&dst);
    void *bad=(void *)1;
    CHECK(FAILED(METHOD(dev,29,SmallPlaced)(dev,heap,info.Alignment-1,&d,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&bad))&&!bad);
    D3D12_CPU_DESCRIPTOR_HANDLE view={(SIZE_T)arenas[0]+64*32};
    METHOD(dev,18,WriteSrv)(dev,dst,NULL,view);
    uint32_t key[8];memcpy(key,(void *)view.ptr,32);
    CHECK(key[0]&&key[3]>>28==(exact?8u:12u)&&((key[1]>>20)&511)==typed_cases[which].gfx);
    CHECK(key[4]==(unsigned)(d.DepthOrArraySize-1)&&key[6]==((unsigned)(d.MipLevels-1)<<16));
    if(!exact){
        D3D12_SHADER_RESOURCE_VIEW_DESC srv={.Format=d.Format,.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE1DARRAY,
            .Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,.Texture1DArray={.MostDetailedMip=1,.MipLevels=1,.FirstArraySlice=1,.ArraySize=1}};
        METHOD(dev,18,WriteSrv)(dev,dst,&srv,view);
        uint32_t *sub=(uint32_t *)view.ptr;CHECK(sub[0]==key[0]&&sub[4]==65537&&sub[6]==1);
    }
    enum { stride=2048 };
    const UINT subs=d.DepthOrArraySize*d.MipLevels,bytes=stride*subs;
    BYTE expected[stride*6];memset(expected,0xa7,bytes);
    D3D12_RESOURCE_DESC bd={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=2*bytes,.Height=1,.DepthOrArraySize=1,.MipLevels=1,
        .SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    void *upload=NULL,*read=NULL,*q=NULL,*alloc=NULL,*list=NULL;
    props.Type=D3D12_HEAP_TYPE_UPLOAD;
    CHECK(METHOD(dev,27,SmallCommitted)(dev,&props,0,&bd,D3D12_RESOURCE_STATE_GENERIC_READ,NULL,&IID_ID3D12Resource,&upload)==S_OK);
    bd.Width=bytes;props.Type=D3D12_HEAP_TYPE_READBACK;
    CHECK(METHOD(dev,27,SmallCommitted)(dev,&props,0,&bd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&read)==S_OK);
    void *mapped=NULL;const D3D12_RANGE empty={0,0},whole={0,bytes};
    CHECK(METHOD(upload,8,MapBuffer)(upload,0,&empty,&mapped)==S_OK);
    memset(mapped,0x55,bytes);memset((BYTE *)mapped+bytes,0xa7,bytes);
    for(UINT sub=0;sub<subs;sub++){
        UINT n=((UINT)d.Width>>(sub%d.MipLevels))*texel;
        for(UINT j=0;j<n;j++)((BYTE *)mapped)[sub*stride+j]=expected[sub*stride+j]=(BYTE)(13*j+sub*41+which);
    }
    METHOD(upload,9,UnmapBuffer)(upload,0,NULL);
    D3D12_COMMAND_QUEUE_DESC qd={.Type=D3D12_COMMAND_LIST_TYPE_DIRECT};const UINT ld[]={qd.Type,0,1,0};
    CHECK(METHOD(dev,8,CreateQueue)(dev,&qd,&IID_ID3D12CommandQueue,&q)==S_OK);
    CHECK(METHOD(dev,9,CreateAllocator)(dev,qd.Type,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
    CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
    METHOD(list,15,CopyBuffer)(list,read,0,upload,bytes,bytes);
    D3D12_TEXTURE_COPY_LOCATION im={.pResource=src,.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX};
    D3D12_TEXTURE_COPY_LOCATION fp={.pResource=upload,.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint={.Footprint={.Format=d.Format,.Height=1,.Depth=1}}};
    for(UINT pass=0;pass<2;pass++){
        if(pass){
            msaa_transition(list,src,D3D12_RESOURCE_STATE_COPY_DEST,D3D12_RESOURCE_STATE_COPY_SOURCE);
            METHOD(list,17,CopyResource)(list,dst,src);
            msaa_transition(list,dst,D3D12_RESOURCE_STATE_COPY_DEST,D3D12_RESOURCE_STATE_COPY_SOURCE);
            im.pResource=dst;fp.pResource=read;
        }
        for(UINT sub=0;sub<subs;sub++){
            UINT width=(UINT)d.Width>>(sub%d.MipLevels);
            im.SubresourceIndex=sub;fp.PlacedFootprint.Offset=sub*stride;
            fp.PlacedFootprint.Footprint.Width=width;fp.PlacedFootprint.Footprint.RowPitch=(width*texel+255)&~255u;
            if(pass)METHOD(list,16,CopyTexture)(list,&fp,0,0,0,&im,NULL);
            else METHOD(list,16,CopyTexture)(list,&im,0,0,0,&fp,NULL);
            if(!pass&&!exact&&sub==subs-1){
                const D3D12_BOX part={0,0,0,2,1,1};
                METHOD(list,16,CopyTexture)(list,&im,3,0,0,&fp,&part);
                memcpy(expected+sub*stride+3*texel,expected+sub*stride,2*texel);
            }
        }
    }
    CHECK(METHOD(list,9,ResetAllocator)(list)==S_OK);METHOD(q,10,Execute)(q,1,&list);
    CHECK(METHOD(read,8,MapBuffer)(read,0,&whole,&mapped)==S_OK&&mapped);
    CHECK(!memcmp(mapped,expected,bytes));METHOD(read,9,UnmapBuffer)(read,0,&empty);
    if(exact)printf("V07_1D_SRGB_BYTES_MATCH width=256 payload=1024 padding=1024\n");
    CHECK(!METHOD(list,2,Release)(list));
    if(exact)for(UINT probe=0;probe<5;probe++){
        D3D12_TEXTURE_COPY_LOCATION footprint=fp,image=im;
        UINT x=0;
        switch(probe){
            case 0:footprint.PlacedFootprint.Offset=1;break;
            case 1:footprint.PlacedFootprint.Footprint.Format=DXGI_FORMAT_R8G8B8A8_UNORM;break;
            case 2:image.SubresourceIndex=UINT32_MAX;break;
            case 3:x=UINT32_MAX;break;
            default:footprint.PlacedFootprint.Footprint.RowPitch=255;break;
        }
        CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
        METHOD(list,16,CopyTexture)(list,&footprint,x,0,0,&image,NULL);
        CHECK(FAILED(METHOD(list,9,ResetAllocator)(list)));CHECK(!METHOD(list,2,Release)(list));
    }
    CHECK(!METHOD(alloc,2,Release)(alloc));CHECK(!METHOD(q,2,Release)(q));
    CHECK(!METHOD(read,2,Release)(read));CHECK(!METHOD(upload,2,Release)(upload));
    CHECK(!METHOD(src,2,Release)(src));CHECK(!METHOD(dst,2,Release)(dst));CHECK(!METHOD(heap,2,Release)(heap));
    return 0;
}
static int linear_line_control(void *dev,uint64_t limit){
    D3D12_RESOURCE_DESC d={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE1D,.Width=37,.Height=1,.DepthOrArraySize=3,
        .MipLevels=3,.Format=DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,.SampleDesc={1,0},.Layout=(D3D12_TEXTURE_LAYOUT)256};
    D3D12_RESOURCE_ALLOCATION_INFO info;
    CHECK(METHOD(dev,25,AllocInfo)(&info,dev,1,1,&d)==&info&&info.Alignment==256&&info.SizeInBytes==2304);
    BYTE *data=allocate_above_window(limit,65536);CHECK(data);
    BYTE *target=data+4096,expected[2304];memset(expected,0xa7,sizeof(expected));
    memset(data,0x55,2304);memset(target,0xa7,2304);
    for(UINT layer=0;layer<3;layer++)for(UINT mip=0;mip<3;mip++){
        UINT offset=768*layer+(2-mip)*256;
        for(UINT b=0;b<4*(37u>>mip);b++)expected[offset+b]=data[offset+b]=(BYTE)(layer*47+mip*23+b);
    }
    AddressSrv srv={.view={.Format=d.Format,.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE1DARRAY,
        .Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,.Texture1DArray={.MipLevels=3,.ArraySize=3}},.address=(uintptr_t)data};
    D3D12_CPU_DESCRIPTOR_HANDLE h={(SIZE_T)arenas[0]+64*32};
    METHOD(dev,70,WriteAddressSrv)(dev,&d,&srv,h);
    const UINT words[]={(UINT)(srv.address>>8),(UINT)(srv.address>>40)|(130u<<20),0x80000009u,0xc0020facu,2,0x80400020u,0,0};
    CHECK(!memcmp((void *)h.ptr,words,sizeof(words)));
    void *from=NULL,*to=NULL,*q=NULL,*alloc=NULL,*list=NULL;
    CHECK(METHOD(dev,133,PlaceBuffer)(dev,(uintptr_t)data,&d,0,NULL,&IID_ID3D12Resource,&from)==S_OK&&from);
    CHECK(METHOD(dev,133,PlaceBuffer)(dev,(uintptr_t)target,&d,0,NULL,&IID_ID3D12Resource,&to)==S_OK&&to);
    D3D12_COMMAND_QUEUE_DESC qd={.Type=D3D12_COMMAND_LIST_TYPE_DIRECT};const UINT ld[]={qd.Type,0,1,0};
    CHECK(METHOD(dev,8,CreateQueue)(dev,&qd,&IID_ID3D12CommandQueue,&q)==S_OK);
    CHECK(METHOD(dev,9,CreateAllocator)(dev,qd.Type,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
    CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
    msaa_transition(list,from,D3D12_RESOURCE_STATE_COMMON,D3D12_RESOURCE_STATE_COPY_SOURCE);
    msaa_transition(list,to,D3D12_RESOURCE_STATE_COMMON,D3D12_RESOURCE_STATE_COPY_DEST);
    METHOD(list,17,CopyResource)(list,to,from);CHECK(METHOD(list,9,ResetAllocator)(list)==S_OK);
    METHOD(q,10,Execute)(q,1,&list);CHECK(!memcmp(target,expected,sizeof(expected)));
    CHECK(!METHOD(list,2,Release)(list));CHECK(!METHOD(alloc,2,Release)(alloc));CHECK(!METHOD(q,2,Release)(q));
    CHECK(!METHOD(to,2,Release)(to));CHECK(!METHOD(from,2,Release)(from));CHECK(VirtualFree(data,0,MEM_RELEASE));
    return 0;
}
static int exact_linear_line_control(void *dev,uint64_t limit,UINT64 requested){
    D3D12_RESOURCE_DESC d={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE1D,.Alignment=requested,.Width=256,.Height=1,
        .DepthOrArraySize=1,.MipLevels=1,.Format=DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,.SampleDesc={1,0},
        .Layout=(D3D12_TEXTURE_LAYOUT)256,.Flags=(D3D12_RESOURCE_FLAGS)0x300000};
    D3D12_RESOURCE_ALLOCATION_INFO info,aggregate;
    const UINT64 alignment=requested?4096:256, size=requested?4096:1024;
    AllocInfo query=METHOD(dev,25,AllocInfo);
    CHECK(query(&info,dev,1,1,&d)==&info&&info.Alignment==alignment&&info.SizeInBytes==size);
    RetailResourceDesc1 ext=extend_desc(&d);RetailAllocationInfo1 detail;
    CHECK(METHOD(dev,108,AllocInfo2)(&aggregate,dev,1,1,&ext,&detail)==&aggregate);
    CHECK(aggregate.SizeInBytes==size&&aggregate.Alignment==alignment&&detail.Offset==0&&detail.Alignment==alignment&&detail.SizeInBytes==size);
    for(unsigned probe=0;probe<5;probe++){
        D3D12_RESOURCE_DESC bad=d;
        switch(probe){case 0:bad.Alignment=512;break;case 1:bad.Width=UINT64_MAX;break;case 2:bad.Height=2;break;
            case 3:bad.Flags=(D3D12_RESOURCE_FLAGS)0x300004;break;default:bad.Flags=(D3D12_RESOURCE_FLAGS)0x80000000u;break;}
        CHECK(query(&info,dev,1,1,&bad)==&info&&info.SizeInBytes==UINT64_MAX&&!info.Alignment);
    }
    BYTE *data=allocate_above_window(limit,65536);CHECK(data);
    BYTE *source=data+4096,*target=data+12288,expected[1024];
    memset(data,0xa7,65536);
    for(unsigned i=0;i<sizeof(expected);i++)expected[i]=source[i]=(BYTE)((i*37+i/11+requested/256)%251);
    AddressSrv srv={.view={.Format=d.Format,.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE1D,
        .Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING},.address=(uintptr_t)source};
    uint32_t record[8]={(uint32_t)(srv.address>>8),(uint32_t)(srv.address>>40)|(130u<<20)|(3u<<30),
                        0x8000003fu,0x80000facu,0,0x80400000u,0,0};
    D3D12_CPU_DESCRIPTOR_HANDLE handle={(SIZE_T)arenas[0]+64*32};
    for(UINT all=0;all<2;all++){
        memset((void *)handle.ptr,0xa7,sizeof(record));
        srv.view.Texture1D.MipLevels=all?UINT32_MAX:1;
        METHOD(dev,70,WriteAddressSrv)(dev,&d,&srv,handle);
        CHECK(!memcmp((void *)handle.ptr,record,sizeof(record)));
    }
    void *from=NULL,*middle=NULL,*to=NULL,*alias=NULL,*q=NULL,*alloc=NULL,*list=NULL;
    D3D12_HEAP_PROPERTIES props={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
    CHECK(METHOD(dev,27,SmallCommitted)(dev,&props,0,&d,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&middle)==S_OK&&middle);
    PlaceBuffer place=METHOD(dev,133,PlaceBuffer);
    CHECK(place(dev,(uintptr_t)source,&d,0,NULL,&IID_ID3D12Resource,&from)==S_OK&&from);
    CHECK(FAILED(place(dev,(uintptr_t)source,&d,0,NULL,&IID_ID3D12Resource,&alias))&&!alias);
    CHECK(FAILED(place(dev,(uintptr_t)target+1,&d,0,NULL,&IID_ID3D12Resource,&alias))&&!alias);
    CHECK(place(dev,(uintptr_t)target,&d,0,NULL,&IID_ID3D12Resource,&to)==S_OK&&to);
    D3D12_COMMAND_QUEUE_DESC qd={.Type=D3D12_COMMAND_LIST_TYPE_DIRECT};const UINT ld[]={qd.Type,0,1,0};
    CHECK(METHOD(dev,8,CreateQueue)(dev,&qd,&IID_ID3D12CommandQueue,&q)==S_OK);
    CHECK(METHOD(dev,9,CreateAllocator)(dev,qd.Type,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
    CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
    msaa_transition(list,from,D3D12_RESOURCE_STATE_COMMON,D3D12_RESOURCE_STATE_COPY_SOURCE);
    METHOD(list,17,CopyResource)(list,middle,from);
    msaa_transition(list,middle,D3D12_RESOURCE_STATE_COPY_DEST,D3D12_RESOURCE_STATE_COPY_SOURCE);
    msaa_transition(list,to,D3D12_RESOURCE_STATE_COMMON,D3D12_RESOURCE_STATE_COPY_DEST);
    METHOD(list,17,CopyResource)(list,to,middle);
    CHECK(METHOD(list,9,ResetAllocator)(list)==S_OK);METHOD(q,10,Execute)(q,1,&list);
    CHECK(!memcmp(target,expected,sizeof(expected))&&!memcmp(source,expected,sizeof(expected)));
    for(unsigned i=0;i<65536;i++)if(!(i>=4096&&i<5120)&&!(i>=12288&&i<13312))CHECK(data[i]==0xa7);
    CHECK(!METHOD(list,2,Release)(list));CHECK(!METHOD(alloc,2,Release)(alloc));CHECK(!METHOD(q,2,Release)(q));
    CHECK(!METHOD(to,2,Release)(to));CHECK(!METHOD(middle,2,Release)(middle));CHECK(!METHOD(from,2,Release)(from));
    CHECK(VirtualFree(data,0,MEM_RELEASE));return 0;
}
static int line_matrix(void *dev,uint64_t limit){
    D3D12_RESOURCE_DESC d={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE1D,.Width=256,.Height=1,.DepthOrArraySize=1,
        .MipLevels=1,.Format=DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,.SampleDesc={1,0},.Flags=(D3D12_RESOURCE_FLAGS)0x00300000u};
    AllocInfo query=METHOD(dev,25,AllocInfo);D3D12_RESOURCE_ALLOCATION_INFO info;
    for(UINT i=0;i<8;i++){
        D3D12_RESOURCE_DESC bad=d;
        switch(i){case 0:bad.Height=2;break;case 1:bad.Width=0;break;case 2:bad.SampleDesc.Count=4;break;
            case 3:bad.Alignment=8192;break;case 4:bad.DepthOrArraySize=0;break;case 5:bad.MipLevels=10;break;
            case 6:bad.Layout=(D3D12_TEXTURE_LAYOUT)261;break;default:bad.Format=DXGI_FORMAT_D32_FLOAT;break;}
        CHECK(query(&info,dev,1,1,&bad)==&info&&info.SizeInBytes==UINT64_MAX);
    }
    unsigned storage=0,exact=0;
    for(UINT i=0;i<sizeof(typed_cases)/sizeof(typed_cases[0]);i++){
        if(typed_cases[i].dxgi==29){CHECK(!line_roundtrip(dev,i,1));exact++;}
        CHECK(!line_roundtrip(dev,i,0));
        d.Format=(DXGI_FORMAT)typed_cases[i].dxgi;d.Flags=D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;d.DepthOrArraySize=2;d.MipLevels=2;
        CHECK(query(&info,dev,1,1,&d)==&info);
        if(info.SizeInBytes==UINT64_MAX){printf("V07_1D_STORAGE_UNSUPPORTED format=%u\n",(UINT)d.Format);continue;}
        CHECK(d.Format!=DXGI_FORMAT_R8G8B8A8_UNORM_SRGB);
        D3D12_HEAP_PROPERTIES props={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
        void *r=NULL;CHECK(METHOD(dev,27,SmallCommitted)(dev,&props,0,&d,D3D12_RESOURCE_STATE_UNORDERED_ACCESS,NULL,&IID_ID3D12Resource,&r)==S_OK);
        D3D12_CPU_DESCRIPTOR_HANDLE h={(SIZE_T)arenas[0]+64*32};
        D3D12_UNORDERED_ACCESS_VIEW_DESC view={.Format=d.Format,.ViewDimension=D3D12_UAV_DIMENSION_TEXTURE1DARRAY,.Texture1DArray={.MipSlice=1,.FirstArraySlice=1,.ArraySize=1}};
        METHOD(dev,19,WriteUav)(dev,r,NULL,&view,h);
        uint32_t *key=(uint32_t *)h.ptr;CHECK(key[0]&&key[3]>>28==12&&key[4]==65537&&key[6]==1);
        CHECK(!METHOD(r,2,Release)(r));storage++;
    }
    CHECK(exact==1&&storage>0);
    CHECK(!linear_line_control(dev,limit));
    CHECK(!exact_linear_line_control(dev,limit,0));CHECK(!exact_linear_line_control(dev,limit,4096));
    puts("V07_LINEAR_1D_ADDRESS_SRV=PASS kind=8 bytes=32 requested=0,4096");
    puts("V07_MVP_LINEAR_1D_CONTROL=PASS requested=0,4096 payload_each=1024");
    printf("V07_MVP_1D_CONTROL=PASS formats=37 array_mips=3 layers=2 storage=%u\n",storage);fflush(stdout);return 0;
}
