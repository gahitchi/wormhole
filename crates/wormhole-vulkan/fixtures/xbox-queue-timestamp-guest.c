/* SPDX-License-Identifier: GPL-3.0-only */
/* Retail slot-18 control. Requires a native session satisfying the existing
 * discrete heap policy. No real title or proprietary binary is needed. */
#include <windows.h>
#include <initguid.h>
#include <d3d12.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
static const GUID device11={0x5405c344,0xd457,0x444e,{0xb4,0xdd,0x23,0x66,0xe4,0x5a,0xee,0x39}};
typedef void (WINAPI *Slot)(void);
typedef HRESULT (WINAPI *Factory)(void *,const void *,const GUID *,void **);
typedef HRESULT (WINAPI *ConfigureVm)(void *);
typedef HRESULT (WINAPI *CreateQueue)(void *,const D3D12_COMMAND_QUEUE_DESC *,const GUID *,void **);
typedef HRESULT (WINAPI *ComputeQueue)(void *,const uint32_t *,const GUID *,void **);
typedef HRESULT (WINAPI *Frequency)(void *,UINT64 *);
typedef HRESULT (WINAPI *Calibration)(void *,UINT64 *,UINT64 *);
typedef ULONG (WINAPI *Release)(void *);
typedef HRESULT (WINAPI *CreateHeap)(void *,const D3D12_QUERY_HEAP_DESC *,const GUID *,void **);
typedef HRESULT (WINAPI *CreateAlloc)(void *,D3D12_COMMAND_LIST_TYPE,const GUID *,void **);
typedef HRESULT (WINAPI *CreateList)(void *,const UINT *,void *,void *,const GUID *,void **);
typedef HRESULT (WINAPI *CreateRes)(void *,const D3D12_HEAP_PROPERTIES *,D3D12_HEAP_FLAGS,const D3D12_RESOURCE_DESC *,D3D12_RESOURCE_STATES,const D3D12_CLEAR_VALUE *,const GUID *,void **);
typedef HRESULT (WINAPI *CreateAddressed)(void *,UINT64,const D3D12_RESOURCE_DESC *,D3D12_RESOURCE_STATES,const D3D12_CLEAR_VALUE *,const GUID *,void **);
typedef HRESULT (WINAPI *CreateMemoryHeap)(void *,const D3D12_HEAP_DESC *,const GUID *,void **);
typedef HRESULT (WINAPI *CreatePlaced)(void *,void *,UINT64,const D3D12_RESOURCE_DESC *,D3D12_RESOURCE_STATES,const D3D12_CLEAR_VALUE *,const GUID *,void **);
typedef HRESULT (WINAPI *NoArg)(void *);
typedef HRESULT (WINAPI *CreateFence)(void *,UINT64,D3D12_FENCE_FLAGS,const GUID *,void **);
typedef HRESULT (WINAPI *QueueFence)(void *,void *,UINT64);
typedef void (WINAPI *RegisterAlloc)(void *,uintptr_t,uintptr_t);
static volatile LONG callback_invocations;
static void WINAPI unexpected_alloc_callback(void){InterlockedIncrement(&callback_invocations);}
typedef HRESULT (WINAPI *ResetList)(void *,void *,void *);
typedef HRESULT (WINAPI *PoolReset)(void *,void *,uintptr_t,uintptr_t);
typedef void (WINAPI *QueryCmd)(void *,void *,D3D12_QUERY_TYPE,UINT);
typedef void (WINAPI *ResolveCmd)(void *,void *,D3D12_QUERY_TYPE,UINT,UINT,void *,UINT64);
typedef void (WINAPI *Execute)(void *,UINT,void *const *);
typedef void (WINAPI *ExecuteFrame)(void *,UINT,void *const *,UINT64,UINT);
typedef HRESULT (WINAPI *FrameInterval)(void *,void *,UINT,UINT,UINT);
typedef HRESULT (WINAPI *FrameSchedule)(void *,UINT,UINT,const void *,UINT);
typedef HRESULT (WINAPI *FrameWait)(void *,UINT,UINT,const void *,UINT,UINT64 *);
typedef HRESULT (WINAPI *Map)(void *,UINT,const D3D12_RANGE *,void **);
typedef void (WINAPI *Unmap)(void *,UINT,const D3D12_RANGE *);
typedef UINT64 (WINAPI *Address)(void *);
typedef void (WINAPI *TimestampAt)(void *,UINT64,UINT,UINT,UINT);
typedef void (WINAPI *DwordAt)(void *,UINT64,UINT,UINT,UINT);
typedef void (WINAPI *Copy)(void *,void *,UINT64,void *,UINT64,UINT64);
#define METHOD(obj,index,type) ((type)(*(Slot **)(obj))[index])
#define CHECK(test) do{if(!(test)){fprintf(stderr,"timestamp control failed line %d\n",__LINE__);return 1;}}while(0)
static int query_control(void *dev,void *queue,D3D12_COMMAND_LIST_TYPE type,int retail_callbacks){
    void *heap=NULL,*alloc=NULL,*list=NULL,*dst=NULL;
    D3D12_QUERY_HEAP_DESC hd={.Type=D3D12_QUERY_HEAP_TYPE_TIMESTAMP,.Count=2};
    D3D12_HEAP_PROPERTIES hp={.Type=D3D12_HEAP_TYPE_READBACK,.CreationNodeMask=1,.VisibleNodeMask=1};
    D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=64,.Height=1,.DepthOrArraySize=1,.MipLevels=1,.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    UINT ld[4]={type,retail_callbacks?6:0,1,0};
    CHECK(METHOD(dev,39,CreateHeap)(dev,&hd,&IID_ID3D12QueryHeap,&heap)==S_OK);
    CHECK(METHOD(dev,9,CreateAlloc)(dev,type,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
    unsigned callback_context=0x1234;
    /* Slot 9 is a retail-only extension; base-device controls must not call it. */
    if(retail_callbacks){
        METHOD(alloc,9,RegisterAlloc)(alloc,(uintptr_t)&unexpected_alloc_callback,(uintptr_t)&callback_context);
        CHECK(METHOD(alloc,8,NoArg)(alloc)==S_OK);
    }
    CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
    CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&rd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&dst)==S_OK);
    if(retail_callbacks){
        PoolReset reset=METHOD(list,139,PoolReset);
        CHECK(reset(list,alloc,0,0)==E_INVALIDARG);
        CHECK(METHOD(list,9,NoArg)(list)==S_OK);
        CHECK(reset(list,NULL,0,0)==E_INVALIDARG);
        CHECK(reset(list,dst,0,0)==E_INVALIDARG);
        CHECK(reset(list,alloc,1,0)==E_NOTIMPL);
        CHECK(reset(list,alloc,0,1)==E_NOTIMPL);
        CHECK(reset(list,alloc,0,0)==S_OK);
        CHECK(reset(list,alloc,0,0)==E_INVALIDARG);
    }else{
        CHECK(METHOD(list,139,PoolReset)(list,alloc,0,0)==E_NOTIMPL);
    }
    METHOD(list,28,QueryCmd)(list,heap,D3D12_QUERY_TYPE_TIMESTAMP,0);
    CHECK(METHOD(list,9,NoArg)(list)==E_INVALIDARG);
    if(retail_callbacks)CHECK(METHOD(list,139,PoolReset)(list,alloc,0,0)==S_OK);
    else CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    METHOD(list,29,QueryCmd)(list,heap,D3D12_QUERY_TYPE_TIMESTAMP,2);
    CHECK(METHOD(list,9,NoArg)(list)==E_INVALIDARG);
    if(retail_callbacks)CHECK(METHOD(list,139,PoolReset)(list,alloc,0,0)==S_OK);
    else CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    METHOD(list,30,ResolveCmd)(list,heap,D3D12_QUERY_TYPE_TIMESTAMP,0,2,dst,1);
    CHECK(METHOD(list,9,NoArg)(list)==E_INVALIDARG);
    if(retail_callbacks)CHECK(METHOD(list,139,PoolReset)(list,alloc,0,0)==S_OK);
    else CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    METHOD(list,29,QueryCmd)(list,heap,D3D12_QUERY_TYPE_TIMESTAMP,0);
    METHOD(list,29,QueryCmd)(list,heap,D3D12_QUERY_TYPE_TIMESTAMP,1);
    METHOD(list,30,ResolveCmd)(list,heap,D3D12_QUERY_TYPE_TIMESTAMP,0,2,dst,0);
    METHOD(list,30,ResolveCmd)(list,heap,D3D12_QUERY_TYPE_TIMESTAMP,0,2,dst,16);
    CHECK(METHOD(list,9,NoArg)(list)==S_OK);
    CHECK(METHOD(heap,2,Release)(heap)==4);
    METHOD(queue,10,Execute)(queue,1,&list);
    void *mapped=NULL;D3D12_RANGE read={0,32},written={0,0};
    CHECK(METHOD(dst,8,Map)(dst,0,&read,&mapped)==S_OK&&mapped);
    UINT64 ticks[2];memcpy(ticks,mapped,16);
    CHECK(ticks[0]||ticks[1]);
    CHECK(!memcmp(mapped,(const unsigned char *)mapped+16,16));
    METHOD(dst,9,Unmap)(dst,0,&written);
    CHECK(!METHOD(list,2,Release)(list));
    CHECK(!METHOD(dst,2,Release)(dst));
    CHECK(!METHOD(alloc,2,Release)(alloc));
    CHECK(callback_invocations==0&&callback_context==0x1234);
    if(retail_callbacks){
        printf("V07 ALLOCATOR CALLBACK NATIVE PASS type=%u invoked=0\n",(unsigned)type);
        printf("V07 RETAIL POOL RESET CONTROL PASS type=%u invalid=4 unsupported=2 resets=4\n",(unsigned)type);
    }
    printf("V07 GUEST_TIMESTAMP_QUERY PASS type=%u invalid=3 retained=4\n",(unsigned)type);
    return 0;
}
static int address_control(void *dev,void *queue,D3D12_COMMAND_LIST_TYPE type,int retail){
    void *alloc=NULL,*list=NULL,*source=NULL,*dst=NULL,*memory=NULL;
    D3D12_HEAP_PROPERTIES hp={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
    D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=64,.Height=1,.DepthOrArraySize=1,.MipLevels=1,.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR,.Flags=D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS};
    UINT ld[4]={type,0,1,0};
    CHECK(METHOD(dev,9,CreateAlloc)(dev,type,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
    CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
    D3D12_HEAP_DESC memory_desc={.SizeInBytes=65536,.Properties=hp,.Flags=D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS};
    CHECK(METHOD(dev,28,CreateMemoryHeap)(dev,&memory_desc,&IID_ID3D12Heap,&memory)==S_OK);
    CHECK(METHOD(dev,29,CreatePlaced)(dev,memory,0,&rd,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,&source)==S_OK);
    UINT64 va=METHOD(source,11,Address)(source);CHECK(va&&va%8==0);
    hp.Type=D3D12_HEAP_TYPE_READBACK;rd.Flags=D3D12_RESOURCE_FLAG_NONE;
    CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&rd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&dst)==S_OK);
    TimestampAt at=METHOD(list,72,TimestampAt);
    at(list,va+1,0,0,1);CHECK(METHOD(list,9,NoArg)(list)==E_INVALIDARG);
    CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    at(list,va,0,1,1);CHECK(METHOD(list,9,NoArg)(list)==E_INVALIDARG);
    CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    at(list,va+64,0,0,1);CHECK(FAILED(METHOD(list,9,NoArg)(list)));
    CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    for(unsigned pass=0;pass<2;pass++){
        at(list,va+8,0,0,1);
        at(list,va+16,0,0,1);
        METHOD(list,15,Copy)(list,dst,0,source,8,16);
        METHOD(list,15,Copy)(list,dst,16,source,8,16);
        CHECK(METHOD(list,9,NoArg)(list)==S_OK);
        METHOD(queue,10,Execute)(queue,1,&list);
        void *mapped=NULL;D3D12_RANGE read={0,32},written={0,0};
        CHECK(METHOD(dst,8,Map)(dst,0,&read,&mapped)==S_OK&&mapped);
        UINT64 ticks[2];memcpy(ticks,mapped,16);
        CHECK(ticks[0]||ticks[1]);
        CHECK(!memcmp(mapped,(const unsigned char *)mapped+16,16));
        METHOD(dst,9,Unmap)(dst,0,&written);
        if(!pass)CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    }
    CHECK(METHOD(source,2,Release)(source)==4);
    /* Source remains retained by the list. Reacquire its caller reference
     * before resetting, which releases the previous recording. */
    CHECK(METHOD(source,1,Release)(source)==5);
    CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    DwordAt dw=METHOD(list,71,DwordAt);
    dw(list,va+1,1,0,0);CHECK(METHOD(list,9,NoArg)(list)==E_INVALIDARG);
    CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    dw(list,va,1,1,0);CHECK(METHOD(list,9,NoArg)(list)==E_INVALIDARG);
    CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    dw(list,va+4,0x11223344,0,0);
    METHOD(list,15,Copy)(list,dst,0,source,4,4);
    dw(list,va+4,0x55667788,0,0);
    METHOD(list,15,Copy)(list,dst,4,source,4,4);
    CHECK(METHOD(list,9,NoArg)(list)==S_OK);
    if(!retail&&type==D3D12_COMMAND_LIST_TYPE_COMPUTE){
        void *fence=NULL,*signaler=NULL;D3D12_COMMAND_QUEUE_DESC qd={.Type=D3D12_COMMAND_LIST_TYPE_DIRECT};
        CHECK(METHOD(dev,36,CreateFence)(dev,0,D3D12_FENCE_FLAG_NONE,&IID_ID3D12Fence,&fence)==S_OK);
        CHECK(METHOD(dev,8,CreateQueue)(dev,&qd,&IID_ID3D12CommandQueue,&signaler)==S_OK);
        CHECK(METHOD(queue,15,QueueFence)(queue,fence,1)==S_OK);
        METHOD(queue,10,Execute)(queue,1,&list);
        CHECK(METHOD(alloc,8,NoArg)(alloc)==E_FAIL);
        CHECK(METHOD(source,2,Release)(source)==8);source=NULL;
        CHECK(!METHOD(list,2,Release)(list));list=NULL;
        CHECK(METHOD(signaler,14,QueueFence)(signaler,fence,1)==S_OK);
        CHECK(METHOD(alloc,8,NoArg)(alloc)==S_OK);
        CHECK(!METHOD(signaler,2,Release)(signaler));CHECK(!METHOD(fence,2,Release)(fence));
        puts("V07 GUEST DWORD DEFERRED PASS list_released=1 source_retained=1");
    }else if(retail){
        UINT64 token=0;
        if(type==D3D12_COMMAND_LIST_TYPE_DIRECT){
            CHECK(METHOD(dev,78,FrameInterval)(dev,NULL,16667,2,0)==S_OK);
            CHECK(METHOD(dev,79,FrameSchedule)(dev,0,0,NULL,0)==S_OK);
            CHECK(METHOD(dev,79,FrameSchedule)(dev,2,0,NULL,0)==S_OK);
            CHECK(METHOD(dev,80,FrameWait)(dev,0,1000,NULL,0,&token)==S_OK&&token);
        }
        METHOD(queue,35,ExecuteFrame)(queue,1,&list,token,0);
        if(token){
            UINT64 same=token;
            CHECK(METHOD(dev,80,FrameWait)(dev,2,0,NULL,0,&same)==S_FALSE&&same==token);
        }
        printf("V07 RETAIL EXECUTE FRAME PASS type=%u token=%u\n",(unsigned)type,token!=0);
    }else METHOD(queue,10,Execute)(queue,1,&list);
    void *data=NULL;D3D12_RANGE eight={0,8},none={0,0};
    CHECK(METHOD(dst,8,Map)(dst,0,&eight,&data)==S_OK&&data);
    UINT values[2];memcpy(values,data,8);CHECK(values[0]==0x11223344&&values[1]==0x55667788);
    METHOD(dst,9,Unmap)(dst,0,&none);
    if(source)CHECK(METHOD(source,2,Release)(source)==4);
    printf("V07 GUEST DWORD NATIVE PASS type=%u exact=2 invalid=2\n",(unsigned)type);
    if(list)CHECK(!METHOD(list,2,Release)(list));
    CHECK(!METHOD(dst,2,Release)(dst));
    CHECK(!METHOD(alloc,2,Release)(alloc));
    CHECK(!METHOD(memory,2,Release)(memory));
    printf("V07 GUEST_TIMESTAMP_ADDRESS PASS type=%u passes=2 invalid=3\n",(unsigned)type);
    return 0;
}
static int external_control(void *dev,void *queue,D3D12_COMMAND_LIST_TYPE type){
    void *alloc=NULL,*list=NULL,*dst=NULL,*dst2=NULL,*heap=NULL,*upload=NULL,*readback=NULL;
    unsigned char *memory=VirtualAlloc(NULL,65536,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);
    CHECK(memory);
    memset(memory,0xa7,128);
    D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=64,.Height=1,.DepthOrArraySize=1,.MipLevels=1,.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    D3D12_QUERY_HEAP_DESC hd={.Type=D3D12_QUERY_HEAP_TYPE_TIMESTAMP,.Count=1};
    UINT ld[4]={type,0,1,0};
    CHECK(METHOD(dev,44,CreateAddressed)(dev,(UINT64)(uintptr_t)memory,&rd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&dst)==S_OK);
    CHECK(METHOD(dev,44,CreateAddressed)(dev,(UINT64)(uintptr_t)(memory+64),&rd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&dst2)==S_OK);
    D3D12_HEAP_PROPERTIES hp={.Type=D3D12_HEAP_TYPE_UPLOAD,.CreationNodeMask=1,.VisibleNodeMask=1};
    CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&rd,D3D12_RESOURCE_STATE_GENERIC_READ,NULL,&IID_ID3D12Resource,&upload)==S_OK);
    hp.Type=D3D12_HEAP_TYPE_READBACK;
    CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&rd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&readback)==S_OK);
    void *mapped=NULL;D3D12_RANGE empty={0,0},full={0,64};
    CHECK(METHOD(upload,8,Map)(upload,0,&empty,&mapped)==S_OK&&mapped);
    for(unsigned i=0;i<64;i++)((unsigned char *)mapped)[i]=(unsigned char)(i^0x5a);
    METHOD(upload,9,Unmap)(upload,0,&full);
    CHECK(METHOD(dev,39,CreateHeap)(dev,&hd,&IID_ID3D12QueryHeap,&heap)==S_OK);
    CHECK(METHOD(dev,9,CreateAlloc)(dev,type,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
    CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
    METHOD(list,29,QueryCmd)(list,heap,D3D12_QUERY_TYPE_TIMESTAMP,0);
    METHOD(list,15,Copy)(list,readback,0,upload,0,32);
    METHOD(list,30,ResolveCmd)(list,heap,D3D12_QUERY_TYPE_TIMESTAMP,0,1,dst,8);
    METHOD(list,30,ResolveCmd)(list,heap,D3D12_QUERY_TYPE_TIMESTAMP,0,1,dst,16);
    METHOD(list,30,ResolveCmd)(list,heap,D3D12_QUERY_TYPE_TIMESTAMP,0,1,dst2,8);
    METHOD(list,72,TimestampAt)(list,(UINT64)(uintptr_t)(memory+32),0,0,1);
    METHOD(list,15,Copy)(list,readback,32,upload,32,32);
    /* Resolve -> external mirror read -> external mirror write -> readback.
     * Each subsequent command must see the just-published value. */
    METHOD(list,15,Copy)(list,dst2,24,dst,8,8);
    METHOD(list,15,Copy)(list,readback,48,dst2,24,8);
    CHECK(METHOD(list,9,NoArg)(list)==S_OK);
    for(unsigned i=0;i<128;i++)CHECK(memory[i]==0xa7);
    METHOD(queue,10,Execute)(queue,1,&list);
    UINT64 a,b,c,d;memcpy(&a,memory+8,8);memcpy(&b,memory+16,8);memcpy(&c,memory+32,8);memcpy(&d,memory+72,8);
    CHECK(a==b&&a==d&&a!=UINT64_C(0xa7a7a7a7a7a7a7a7)&&c!=UINT64_C(0xa7a7a7a7a7a7a7a7));
    UINT64 dependent;memcpy(&dependent,memory+88,8);CHECK(dependent==a);
    for(unsigned i=0;i<128;i++)if(i<8||(i>=24&&i<32)||(i>=40&&i<72)||(i>=80&&i<88)||i>=96)CHECK(memory[i]==0xa7);
    mapped=NULL;CHECK(METHOD(readback,8,Map)(readback,0,&full,&mapped)==S_OK&&mapped);
    for(unsigned i=0;i<64;i++)if(i<48||i>=56)CHECK(((unsigned char *)mapped)[i]==(unsigned char)(i^0x5a));
    UINT64 copied;memcpy(&copied,(unsigned char *)mapped+48,8);CHECK(copied==a);
    METHOD(readback,9,Unmap)(readback,0,&empty);
    CHECK(!METHOD(list,2,Release)(list));
    CHECK(!METHOD(heap,2,Release)(heap));
    CHECK(!METHOD(dst,2,Release)(dst));
    CHECK(!METHOD(dst2,2,Release)(dst2));
    CHECK(!METHOD(upload,2,Release)(upload));
    CHECK(!METHOD(readback,2,Release)(readback));
    CHECK(!METHOD(alloc,2,Release)(alloc));
    CHECK(VirtualFree(memory,0,MEM_RELEASE));
    printf("V07 GUEST_EXTERNAL_TIMESTAMP PASS type=%u queries=4 destinations=2 guards=1 native_copies=2 dependent_copies=2\n",(unsigned)type);
    return 0;
}
/* Synthetic scattered backing, no private runtime or title files.
 * Distinct source/destination mirrors refer to the same guest range. */
typedef HRESULT (WINAPI *RegisterPages)(void *,uint64_t,UINT,SIZE_T *);
typedef void (WINAPI *UnregisterPages)(void *,SIZE_T);
typedef void (WINAPI *FixtureConfigure)(unsigned);
typedef void *(WINAPI *FixturePages)(void);
typedef unsigned (WINAPI *FixtureCounter)(void);
typedef void (WINAPI *FixtureFree)(void);
static int base_xmem_control(void *dev,void *queue,D3D12_COMMAND_LIST_TYPE type){
    HMODULE xm=LoadLibraryW(L"xmem.dll");CHECK(xm);
    FixtureConfigure configure=(FixtureConfigure)(Slot)GetProcAddress(xm,"fixture_configure");
    FixturePages pages=(FixturePages)(Slot)GetProcAddress(xm,"fixture_pages");
    FixtureCounter acquired=(FixtureCounter)(Slot)GetProcAddress(xm,"fixture_acquired");
    FixtureCounter released=(FixtureCounter)(Slot)GetProcAddress(xm,"fixture_released");
    FixtureCounter notes=(FixtureCounter)(Slot)GetProcAddress(xm,"fixture_notes");
    FixtureCounter note_bytes=(FixtureCounter)(Slot)GetProcAddress(xm,"fixture_note_bytes");
    FixtureCounter invalid=(FixtureCounter)(Slot)GetProcAddress(xm,"fixture_note_invalid");
    FixtureFree free_pages=(FixtureFree)(Slot)GetProcAddress(xm,"fixture_free_pages");
    CHECK(configure&&pages&&acquired&&released&&notes&&note_bytes&&invalid&&free_pages);
    unsigned char *mem=pages();CHECK(mem);configure(7);
    memset(mem,0xa7,3*65536);
    SIZE_T pool=0;CHECK(METHOD(dev,74,RegisterPages)(dev,0x10000,2,&pool)==S_OK&&pool);
    D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=64,.Height=1,.DepthOrArraySize=1,.MipLevels=1,.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    void *src=NULL,*dst=NULL,*readback=NULL,*heap=NULL,*alloc=NULL,*list=NULL;
    CHECK(METHOD(dev,44,CreateAddressed)(dev,0x1ffe0,&rd,D3D12_RESOURCE_STATE_GENERIC_READ,NULL,&IID_ID3D12Resource,&src)==S_OK);
    CHECK(METHOD(dev,44,CreateAddressed)(dev,0x1ffe0,&rd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&dst)==S_OK);
    D3D12_HEAP_PROPERTIES hp={.Type=D3D12_HEAP_TYPE_READBACK,.CreationNodeMask=1,.VisibleNodeMask=1};
    CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&rd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&readback)==S_OK);
    D3D12_QUERY_HEAP_DESC hd={.Type=D3D12_QUERY_HEAP_TYPE_TIMESTAMP,.Count=8};
    CHECK(METHOD(dev,39,CreateHeap)(dev,&hd,&IID_ID3D12QueryHeap,&heap)==S_OK);
    UINT ld[4]={type,0,1,0};
    CHECK(METHOD(dev,9,CreateAlloc)(dev,type,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
    CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
    for(UINT i=0;i<8;i++)METHOD(list,29,QueryCmd)(list,heap,D3D12_QUERY_TYPE_TIMESTAMP,i);
    METHOD(list,30,ResolveCmd)(list,heap,D3D12_QUERY_TYPE_TIMESTAMP,0,8,dst,0);
    METHOD(list,15,Copy)(list,readback,0,src,0,64);
    CHECK(METHOD(list,9,NoArg)(list)==S_OK);
    METHOD(queue,10,Execute)(queue,1,&list);
    void *mapped=NULL;D3D12_RANGE full={0,64},empty={0,0};
    CHECK(METHOD(readback,8,Map)(readback,0,&full,&mapped)==S_OK&&mapped);
    CHECK(!memcmp(mapped,mem+65536-32,32)&&!memcmp((unsigned char *)mapped+32,mem+2*65536,32));
    UINT64 ticks[8];memcpy(ticks,mapped,64);for(unsigned i=0;i<8;i++)CHECK(ticks[i]!=UINT64_C(0xa7a7a7a7a7a7a7a7));
    CHECK(mem[65536-33]==0xa7&&mem[2*65536+32]==0xa7);
    METHOD(readback,9,Unmap)(readback,0,&empty);
    CHECK(!METHOD(list,2,Release)(list));CHECK(!METHOD(heap,2,Release)(heap));
    CHECK(!METHOD(src,2,Release)(src));CHECK(!METHOD(dst,2,Release)(dst));
    CHECK(!METHOD(readback,2,Release)(readback));CHECK(!METHOD(alloc,2,Release)(alloc));
    METHOD(dev,75,UnregisterPages)(dev,pool);
    CHECK(acquired()==released()&&notes()==2&&note_bytes()==64&&invalid()==0);
    puts("V07 PRODUCTION XMEM TIMESTAMP PASS scatter=2 dependent_copy=1 guards=2 leases=balanced");
    /* Raw arena control: no resource or registered pool names this page.
     * The synthetic XMem export is the sole source of ownership. */
    configure(9);memset(mem,0xa7,65536);
    unsigned old_notes=notes(),old_bytes=note_bytes();
    CHECK(METHOD(dev,9,CreateAlloc)(dev,type,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
    CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
    DwordAt dw=METHOD(list,71,DwordAt);
    dw(list,0x10004,0x11111111,0,0);
    CHECK(METHOD(list,9,NoArg)(list)==S_OK);
    void *second_alloc=NULL,*second_list=NULL;
    CHECK(METHOD(dev,9,CreateAlloc)(dev,type,&IID_ID3D12CommandAllocator,&second_alloc)==S_OK);
    CHECK(METHOD(dev,73,CreateList)(dev,ld,second_alloc,NULL,&IID_ID3D12GraphicsCommandList,&second_list)==S_OK);
    dw(second_list,0x10004,0x12345678,0,0);
    dw(second_list,0x10008,0x87654321,0,0);
    CHECK(METHOD(second_list,9,NoArg)(second_list)==S_OK);
    for(unsigned i=0;i<16;i++)CHECK(mem[i]==0xa7);
    void *recordings[2]={list,second_list};
    METHOD(queue,10,Execute)(queue,2,recordings);
    CHECK(!METHOD(second_list,2,Release)(second_list));
    CHECK(!METHOD(second_alloc,2,Release)(second_alloc));
    UINT got[2];memcpy(got,mem+4,8);CHECK(got[0]==0x12345678&&got[1]==0x87654321);
    for(unsigned i=0;i<16;i++)if(i<4||i>=12)CHECK(mem[i]==0xa7);
    CHECK(!METHOD(list,2,Release)(list));CHECK(!METHOD(alloc,2,Release)(alloc));
    CHECK(acquired()==released()&&notes()==old_notes+3&&note_bytes()==old_bytes+12&&invalid()==0);
    CHECK(METHOD(dev,9,CreateAlloc)(dev,type,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
    CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
    dw(list,0x20004,1,0,0);CHECK(FAILED(METHOD(list,9,NoArg)(list)));
    CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    dw(list,0x10004,0,0,0);
    FixtureFree invalidate=(FixtureFree)(Slot)GetProcAddress(xm,"fixture_invalidate");CHECK(invalidate);
    invalidate();
    CHECK(METHOD(list,9,NoArg)(list)==E_FAIL);
    CHECK(!METHOD(list,2,Release)(list));CHECK(!METHOD(alloc,2,Release)(alloc));
    memcpy(got,mem+4,8);CHECK(got[0]==0x12345678&&got[1]==0x87654321);
    CHECK(acquired()==released()&&notes()==old_notes+3&&note_bytes()==old_bytes+12&&invalid()==0);
    /* Once the invalidated recording has been released, a fresh
     * acquisition must get a new live watch and independent mirror. */
    CHECK(METHOD(dev,9,CreateAlloc)(dev,type,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
    CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
    dw(list,0x10004,0xabcdef01,0,0);
    CHECK(METHOD(list,9,NoArg)(list)==S_OK);
    METHOD(queue,10,Execute)(queue,1,&list);
    memcpy(got,mem+4,8);CHECK(got[0]==0xabcdef01&&got[1]==0x87654321);
    CHECK(!METHOD(list,2,Release)(list));CHECK(!METHOD(alloc,2,Release)(alloc));
    CHECK(acquired()==released()&&notes()==old_notes+4&&note_bytes()==old_bytes+16&&invalid()==0);
    free_pages();FreeLibrary(xm);
    puts("V07 PRODUCTION XMEM DWORD PASS exact=2 guards=2 leases=balanced repeated=1 unknown=1 retired=1");
    puts("V07 DWORD SHARED MIRROR PASS lists=2 overlap=1 reacquired=1");
    return 0;
}
typedef HRESULT (WINAPI *FixtureVirtualAllocate)(uint64_t *);
typedef HRESULT (WINAPI *FixtureVirtualFree)(void);
typedef void *(WINAPI *FullVirtualAllocate)(void *,SIZE_T,DWORD,uint64_t,DWORD);
typedef BOOL (WINAPI *FullVirtualFree)(void *,SIZE_T,DWORD);
typedef HRESULT (WINAPI *FullVirtualEnable)(void);
static HRESULT control_virtual_allocate(FixtureVirtualAllocate fixture,FullVirtualAllocate full,uint64_t *base){
    if(!full)return fixture(base);
    void *p=full(NULL,65536,0x20401000u,0x283,0x42404u);
    if(!p){DWORD e=GetLastError();return e?HRESULT_FROM_WIN32(e):E_FAIL;}
    *base=(uintptr_t)p;return S_OK;
}
static HRESULT control_virtual_free(FixtureVirtualFree fixture,FullVirtualFree full,uint64_t base){
    if(!full)return fixture();
    if(full((void *)(uintptr_t)base,0,MEM_RELEASE))return S_OK;
    DWORD e=GetLastError();return e?HRESULT_FROM_WIN32(e):E_FAIL;
}
static int virtual_dword_control(void *dev,void *queue,D3D12_COMMAND_LIST_TYPE type){
    HMODULE xm=LoadLibraryW(L"xmem.dll");CHECK(xm);
    FixtureConfigure configure=(FixtureConfigure)(Slot)GetProcAddress(xm,"fixture_configure");
    FixtureVirtualAllocate allocate=(FixtureVirtualAllocate)(Slot)GetProcAddress(xm,"fixture_virtual_allocate");
    FixtureVirtualFree free_owned=(FixtureVirtualFree)(Slot)GetProcAddress(xm,"fixture_virtual_free");
    FullVirtualAllocate full_alloc=NULL;FullVirtualFree full_free=NULL;
    if(getenv("WORMHOLE_TEST_TIMESTAMP_FULL_VIRTUAL")){
        FullVirtualEnable enable=(FullVirtualEnable)(Slot)GetProcAddress(xm,"WormholeEnableCooperativeVirtualMemoryV1");
        full_alloc=(FullVirtualAllocate)(Slot)GetProcAddress(xm,"XMemVirtualAlloc");
        full_free=(FullVirtualFree)(Slot)GetProcAddress(xm,"WormholeVirtualFreeV1");
        CHECK(!configure&&!allocate&&!free_owned&&enable&&full_alloc&&full_free);
        const char *automatic=getenv("WORMHOLE_TEST_TIMESTAMP_AUTO_VIRTUAL");
        if(automatic){
            const char *activate=getenv("WORMHOLE_WINE_VM_ACTIVATE");
            CHECK(!strcmp(automatic,"1")&&activate&&!strcmp(activate,"1"));
        }else CHECK(enable()==S_OK);
    }else{
        CHECK(allocate&&free_owned);
        if(getenv("WORMHOLE_TEST_TIMESTAMP_REAL_VIRTUAL"))CHECK(!configure);
        else{CHECK(configure);configure(9);}
    }
    uint64_t base=0;CHECK(control_virtual_allocate(allocate,full_alloc,&base)==S_OK&&base);
    unsigned char *mem=(unsigned char *)(uintptr_t)base;memset(mem,0xa7,65536);
    void *unowned=VirtualAlloc(NULL,65536,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);CHECK(unowned);
    void *alloc=NULL,*list=NULL,*second_alloc=NULL,*second_list=NULL;
    UINT ld[4]={type,0,1,0};
    CHECK(METHOD(dev,9,CreateAlloc)(dev,type,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
    CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
    DwordAt dw=METHOD(list,71,DwordAt);
    dw(list,(uintptr_t)unowned,1,0,0);
    CHECK(FAILED(METHOD(list,9,NoArg)(list)));
    CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    CHECK(VirtualFree(unowned,0,MEM_RELEASE));
    dw(list,base+4,0x11111111,0,0);
    CHECK(METHOD(list,9,NoArg)(list)==S_OK);
    CHECK(METHOD(dev,9,CreateAlloc)(dev,type,&IID_ID3D12CommandAllocator,&second_alloc)==S_OK);
    CHECK(METHOD(dev,73,CreateList)(dev,ld,second_alloc,NULL,&IID_ID3D12GraphicsCommandList,&second_list)==S_OK);
    dw(second_list,base+4,0x12345678,0,0);
    dw(second_list,base+8,0x87654321,0,0);
    dw(second_list,base+65532,0,0,0);
    CHECK(METHOD(second_list,9,NoArg)(second_list)==S_OK);
    CHECK(control_virtual_free(free_owned,full_free,base)==HRESULT_FROM_WIN32(ERROR_BUSY));
    for(unsigned i=0;i<16;i++)CHECK(mem[i]==0xa7);
    CHECK(mem[65532]==0xa7);
    void *recordings[2]={list,second_list};
    METHOD(queue,10,Execute)(queue,2,recordings);
    UINT values[2],last=1;memcpy(values,mem+4,8);memcpy(&last,mem+65532,4);
    CHECK(values[0]==0x12345678&&values[1]==0x87654321&&!last&&mem[65531]==0xa7);
    for(unsigned i=0;i<16;i++)if(i<4||i>=12)CHECK(mem[i]==0xa7);
    CHECK(!METHOD(second_list,2,Release)(second_list));
    CHECK(!METHOD(second_alloc,2,Release)(second_alloc));
    CHECK(control_virtual_free(free_owned,full_free,base)==HRESULT_FROM_WIN32(ERROR_BUSY));
    CHECK(!METHOD(list,2,Release)(list));CHECK(!METHOD(alloc,2,Release)(alloc));
    CHECK(control_virtual_free(free_owned,full_free,base)==S_OK);
    MEMORY_BASIC_INFORMATION m={0};
    CHECK(VirtualQuery(mem,&m,sizeof(m))==sizeof(m)&&m.State==MEM_FREE);
    if(type==D3D12_COMMAND_LIST_TYPE_COMPUTE){
        /* Deferred snapshot must retain the mirror and allocator even
         * after the caller releases the original command list. */
        CHECK(control_virtual_allocate(allocate,full_alloc,&base)==S_OK&&base);
        mem=(unsigned char *)(uintptr_t)base;memset(mem,0xa7,16);
        alloc=NULL;list=NULL;void *fence=NULL,*signaler=NULL;
        D3D12_COMMAND_QUEUE_DESC qd={.Type=D3D12_COMMAND_LIST_TYPE_DIRECT};
        CHECK(METHOD(dev,9,CreateAlloc)(dev,type,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
        CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
        CHECK(METHOD(dev,36,CreateFence)(dev,0,D3D12_FENCE_FLAG_NONE,&IID_ID3D12Fence,&fence)==S_OK);
        CHECK(METHOD(dev,8,CreateQueue)(dev,&qd,&IID_ID3D12CommandQueue,&signaler)==S_OK);
        dw(list,base+4,0x11223344,0,0);
        dw(list,base+4,0x55667788,0,0);
        dw(list,base+8,0xabcdef01,0,0);
        CHECK(METHOD(list,9,NoArg)(list)==S_OK);
        CHECK(METHOD(queue,15,QueueFence)(queue,fence,1)==S_OK);
        METHOD(queue,10,Execute)(queue,1,&list);
        CHECK(METHOD(alloc,8,NoArg)(alloc)==E_FAIL);
        CHECK(!METHOD(list,2,Release)(list));
        CHECK(control_virtual_free(free_owned,full_free,base)==HRESULT_FROM_WIN32(ERROR_BUSY));
        for(unsigned i=0;i<16;i++)CHECK(mem[i]==0xa7);
        CHECK(METHOD(signaler,14,QueueFence)(signaler,fence,1)==S_OK);
        memcpy(values,mem+4,8);CHECK(values[0]==0x55667788&&values[1]==0xabcdef01);
        for(unsigned i=0;i<16;i++)if(i<4||i>=12)CHECK(mem[i]==0xa7);
        CHECK(METHOD(alloc,8,NoArg)(alloc)==S_OK);
        CHECK(!METHOD(alloc,2,Release)(alloc));
        CHECK(!METHOD(signaler,2,Release)(signaler));CHECK(!METHOD(fence,2,Release)(fence));
        CHECK(control_virtual_free(free_owned,full_free,base)==S_OK);
        puts("V07 VIRTUAL DWORD DEFERRED PASS list_released=1 busy=1 ordered=3 guards=1 released=1");
    }
    FreeLibrary(xm);
    printf("V07 VIRTUAL DWORD GPU PASS type=%u writes=4 lists=2 busy=2 guards=1 unknown=1 released=1\n",(unsigned)type);
    return 0;
}
/* Slot 74 candidate: execute-time satisfied waits only. A producer in the
 * prefix makes the condition true; the suffix must observe that ordering.
 * A separate negative mode deliberately exercises fail-closed execution. */
typedef void (WINAPI *Wait64At)(void *,UINT64,UINT,UINT64,UINT);
static int wait64_control(void *dev,void *queue,D3D12_COMMAND_LIST_TYPE type){
    CHECK(getenv("WORMHOLE_TEST_TIMESTAMP_FULL_VIRTUAL"));
    CHECK(getenv("WORMHOLE_TEST_TIMESTAMP_AUTO_VIRTUAL"));
    HMODULE xm=LoadLibraryW(L"xmem.dll");CHECK(xm);
    FullVirtualAllocate allocate=(FullVirtualAllocate)(Slot)GetProcAddress(xm,"XMemVirtualAlloc");
    FullVirtualFree free_owned=(FullVirtualFree)(Slot)GetProcAddress(xm,"WormholeVirtualFreeV1");
    CHECK(allocate&&free_owned);
    uint64_t base=0;CHECK(control_virtual_allocate(NULL,allocate,&base)==S_OK&&base);
    uint64_t *counter=(uint64_t *)(uintptr_t)base;
    uint32_t *payload=(uint32_t *)(uintptr_t)(base+8);
    *counter=UINT64_C(0x100000001);*payload=0xa7a7a7a7;
    void *alloc=NULL,*list=NULL;UINT ld[4]={type,0,1,0};
    CHECK(METHOD(dev,9,CreateAlloc)(dev,type,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
    CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
    Wait64At wait=METHOD(list,74,Wait64At);
    DwordAt dw=METHOD(list,71,DwordAt);
    dw(list,base,2,0,0);
    uint64_t reference=UINT64_C(0x100000002);
    if(getenv("WORMHOLE_TEST_TIMESTAMP_WAIT64_UNSATISFIED"))reference++;
    wait(list,base,7,reference,1);
    dw(list,base+8,0x12345678,0,0);
    CHECK(METHOD(list,9,NoArg)(list)==S_OK);
    CHECK(*counter==UINT64_C(0x100000001)&&*payload==0xa7a7a7a7);
    CHECK(control_virtual_free(NULL,free_owned,base)==HRESULT_FROM_WIN32(ERROR_BUSY));
    METHOD(queue,10,Execute)(queue,1,&list);
    CHECK(!getenv("WORMHOLE_TEST_TIMESTAMP_WAIT64_UNSATISFIED"));
    CHECK(*counter==UINT64_C(0x100000002)&&*payload==0x12345678);
    CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    /* Wait-only list. CPU changes the counter after Close, across the
     * signed/unsigned boundary. A recording-time or signed check fails. */
    *counter=0;
    wait(list,base,7,UINT64_C(0x7fffffffffffffff),1);
    CHECK(METHOD(list,9,NoArg)(list)==S_OK);
    *counter=UINT64_C(0x8000000000000000);
    METHOD(queue,10,Execute)(queue,1,&list);
    CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    wait(list,base+4,7,0,1);
    CHECK(FAILED(METHOD(list,9,NoArg)(list)));
    CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    wait(list,base,7,0,3);
    CHECK(FAILED(METHOD(list,9,NoArg)(list)));
    CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    wait(list,base,6,0,1);
    CHECK(FAILED(METHOD(list,9,NoArg)(list)));
    CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    void *unowned=VirtualAlloc(NULL,65536,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);
    CHECK(unowned);
    wait(list,(uintptr_t)unowned,7,0,1);
    CHECK(FAILED(METHOD(list,9,NoArg)(list)));
    CHECK(VirtualFree(unowned,0,MEM_RELEASE));
    CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    wait(list,base,7,0,1);wait(list,base,7,0,1);
    CHECK(FAILED(METHOD(list,9,NoArg)(list)));
    CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    /* An existing fence dependency must snapshot and retain the wait. */
    void *fence=NULL;
    CHECK(METHOD(dev,36,CreateFence)(dev,0,D3D12_FENCE_FLAG_NONE,&IID_ID3D12Fence,&fence)==S_OK);
    *counter=0;*payload=0;
    wait(list,base,7,9,1);
    dw(list,base+8,0xabcdef01,0,0);
    CHECK(METHOD(list,9,NoArg)(list)==S_OK);
    CHECK(METHOD(queue,15,QueueFence)(queue,fence,1)==S_OK);
    METHOD(queue,10,Execute)(queue,1,&list);
    CHECK(!METHOD(list,2,Release)(list));
    CHECK(control_virtual_free(NULL,free_owned,base)==HRESULT_FROM_WIN32(ERROR_BUSY));
    CHECK(*payload==0);
    *counter=9;
    typedef HRESULT (WINAPI *CpuSignal)(void *,UINT64);
    CHECK(METHOD(fence,10,CpuSignal)(fence,1)==S_OK);
    CHECK(*payload==0xabcdef01);
    CHECK(!METHOD(alloc,2,Release)(alloc));CHECK(!METHOD(fence,2,Release)(fence));
    CHECK(control_virtual_free(NULL,free_owned,base)==S_OK);
    FreeLibrary(xm);
    printf("V07 WAIT64 ORDERED CONTROL PASS type=%u prefix=1 suffix=1 unsigned=1 invalid=5 deferred=1 release=1\n",(unsigned)type);
    return 0;
}
/* Independently declared measured texture barrier ABI. A real clear and
 * readback check both the guest state update and the native image path. */
typedef struct { uint32_t type,count; const void *records; } BarrierGroup146;
typedef struct {
    uint32_t sync_before,sync_after,access_before,access_after,layout_before,layout_after;
    void *resource; uint32_t subresources[6],flags;
} TextureBarrier146;
_Static_assert(sizeof(TextureBarrier146)==64&&sizeof(BarrierGroup146)==16,"barrier ABI");
typedef void (WINAPI *Barrier146)(void *,UINT,const BarrierGroup146 *);
typedef HRESULT (WINAPI *BarrierCreateDescriptors)(void *,const D3D12_DESCRIPTOR_HEAP_DESC *,const GUID *,void **);
typedef SIZE_T (WINAPI *BarrierCpuHandle)(void *);
typedef void (WINAPI *BarrierCreateRtv)(void *,void *,const D3D12_RENDER_TARGET_VIEW_DESC *,D3D12_CPU_DESCRIPTOR_HANDLE);
typedef void (WINAPI *BarrierClearRtv)(void *,D3D12_CPU_DESCRIPTOR_HANDLE,const FLOAT *,UINT,const RECT *);
typedef void (WINAPI *BarrierLegacy)(void *,UINT,const D3D12_RESOURCE_BARRIER *);
typedef void (WINAPI *BarrierCopyTexture)(void *,const D3D12_TEXTURE_COPY_LOCATION *,UINT,UINT,UINT,const D3D12_TEXTURE_COPY_LOCATION *,const D3D12_BOX *);
static int barrier146_control(void *dev,void *queue){
    HMODULE xm=LoadLibraryW(L"xmem.dll");CHECK(xm);
    FullVirtualAllocate allocate=(FullVirtualAllocate)(Slot)GetProcAddress(xm,"XMemVirtualAlloc");
    FullVirtualFree free_owned=(FullVirtualFree)(Slot)GetProcAddress(xm,"WormholeVirtualFreeV1");
    CHECK(allocate&&free_owned);
    uint64_t base=0;CHECK(control_virtual_allocate(NULL,allocate,&base)==S_OK&&base);
    uint64_t *counter=(uint64_t *)(uintptr_t)base;
    uint32_t *payload=(uint32_t *)(uintptr_t)(base+8);
    *counter=0;*payload=0;
    void *alloc=NULL,*list=NULL,*image=NULL,*dst=NULL,*heap=NULL;
    UINT ld[4]={D3D12_COMMAND_LIST_TYPE_DIRECT,0,1,0};
    D3D12_HEAP_PROPERTIES hp={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
    D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=4,.Height=4,.DepthOrArraySize=1,.MipLevels=1,
        .Format=DXGI_FORMAT_R8G8B8A8_UNORM,.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN,
        .Flags=D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET|D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS};
    CHECK(METHOD(dev,9,CreateAlloc)(dev,D3D12_COMMAND_LIST_TYPE_DIRECT,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
    CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
    CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&rd,D3D12_RESOURCE_STATE_UNORDERED_ACCESS,NULL,&IID_ID3D12Resource,&image)==S_OK);
    hp.Type=D3D12_HEAP_TYPE_READBACK;
    D3D12_RESOURCE_DESC bd={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=1024,.Height=1,.DepthOrArraySize=1,.MipLevels=1,
        .SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&bd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&dst)==S_OK);
    D3D12_DESCRIPTOR_HEAP_DESC hd={.Type=D3D12_DESCRIPTOR_HEAP_TYPE_RTV,.NumDescriptors=1};
    CHECK(METHOD(dev,14,BarrierCreateDescriptors)(dev,&hd,&IID_ID3D12DescriptorHeap,&heap)==S_OK);
    D3D12_CPU_DESCRIPTOR_HANDLE handle={.ptr=METHOD(heap,9,BarrierCpuHandle)(heap)};
    CHECK(handle.ptr);
    METHOD(dev,20,BarrierCreateRtv)(dev,image,NULL,handle);
    TextureBarrier146 b={0x1000,0x40,0x10,8,3,2,image,{UINT32_MAX,0,0,0,0,0},0};
    BarrierGroup146 g={1,1,&b};
    Barrier146 barrier=METHOD(list,146,Barrier146);
    for(unsigned i=0;i<5;i++){
        TextureBarrier146 invalid=b;BarrierGroup146 bad=g;bad.records=&invalid;
        switch(i){case 0:invalid.flags=1;break;case 1:invalid.subresources[0]=1;break;
            case 2:invalid.resource=NULL;break;case 3:bad.type=2;break;default:invalid.access_after=0;break;}
        barrier(list,1,&bad);
        CHECK(FAILED(METHOD(list,9,NoArg)(list)));
        CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    }
    DwordAt dw=METHOD(list,71,DwordAt);
    Wait64At wait=METHOD(list,74,Wait64At);
    /* Match the observed title list: virtual DWORD and enhanced barrier,
     * without a recorded Wait64 in this list. Verify its resulting state. */
    void *plain=NULL;hp.Type=D3D12_HEAP_TYPE_DEFAULT;
    CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&rd,D3D12_RESOURCE_STATE_UNORDERED_ACCESS,NULL,&IID_ID3D12Resource,&plain)==S_OK);
    b.resource=plain;
    dw(list,base+8,0x44332211,0,0);
    barrier(list,1,&g);
    CHECK(METHOD(list,9,NoArg)(list)==S_OK);
    METHOD(queue,10,Execute)(queue,1,&list);
    CHECK(*payload==0x44332211);
    CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    D3D12_RESOURCE_BARRIER verify_state={.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION};
    verify_state.Transition.pResource=plain;
    verify_state.Transition.Subresource=UINT32_MAX;
    verify_state.Transition.StateBefore=D3D12_RESOURCE_STATE_RENDER_TARGET;
    verify_state.Transition.StateAfter=D3D12_RESOURCE_STATE_COPY_SOURCE;
    METHOD(list,26,BarrierLegacy)(list,1,&verify_state);
    CHECK(METHOD(list,9,NoArg)(list)==S_OK);
    METHOD(queue,10,Execute)(queue,1,&list);
    CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    CHECK(!METHOD(plain,2,Release)(plain));
    b.resource=image;*payload=0;
    dw(list,base,1,0,0);
    barrier(list,1,&g);
    wait(list,base,7,1,1);
    dw(list,base+8,0x11223344,0,0);
    CHECK(METHOD(list,9,NoArg)(list)==S_OK);
    CHECK(*counter==0&&*payload==0);
    METHOD(queue,10,Execute)(queue,1,&list);
    CHECK(*counter==1&&*payload==0x11223344);
    CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    CHECK(control_virtual_free(NULL,free_owned,base)==S_OK);
    const FLOAT red[4]={1,0,0,1};
    METHOD(list,52,BarrierClearRtv)(list,handle,red,0,NULL);
    D3D12_RESOURCE_BARRIER legacy={.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION};
    legacy.Transition.pResource=image;
    legacy.Transition.Subresource=UINT32_MAX;
    legacy.Transition.StateBefore=D3D12_RESOURCE_STATE_RENDER_TARGET;
    legacy.Transition.StateAfter=D3D12_RESOURCE_STATE_COPY_SOURCE;
    METHOD(list,26,BarrierLegacy)(list,1,&legacy);
    D3D12_TEXTURE_COPY_LOCATION from={.pResource=image,.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,.SubresourceIndex=0};
    D3D12_TEXTURE_COPY_LOCATION to={.pResource=dst,.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint={.Offset=0,.Footprint={.Format=DXGI_FORMAT_R8G8B8A8_UNORM,.Width=4,.Height=4,.Depth=1,.RowPitch=256}}};
    METHOD(list,16,BarrierCopyTexture)(list,&to,0,0,0,&from,NULL);
    CHECK(METHOD(list,9,NoArg)(list)==S_OK);
    METHOD(queue,10,Execute)(queue,1,&list);
    void *mapped=NULL;D3D12_RANGE read={0,1024},written={0,0};
    CHECK(METHOD(dst,8,Map)(dst,0,&read,&mapped)==S_OK&&mapped);
    for(unsigned y=0;y<4;y++)for(unsigned x=0;x<4;x++){
        const unsigned char *p=(const unsigned char *)mapped+y*256+x*4;
        CHECK(p[0]==255&&p[1]==0&&p[2]==0&&p[3]==255);
    }
    METHOD(dst,9,Unmap)(dst,0,&written);
    CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    /* Also exercise the unified native image path: barrier and first
     * consumer in one command list, not the segmented transfer path. */
    void *second=NULL;
    hp.Type=D3D12_HEAP_TYPE_DEFAULT;
    CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&rd,D3D12_RESOURCE_STATE_UNORDERED_ACCESS,NULL,&IID_ID3D12Resource,&second)==S_OK);
    METHOD(dev,20,BarrierCreateRtv)(dev,second,NULL,handle);
    b.resource=second;legacy.Transition.pResource=second;from.pResource=second;
    barrier(list,1,&g);
    const FLOAT green[4]={0,1,0,1};
    METHOD(list,52,BarrierClearRtv)(list,handle,green,0,NULL);
    METHOD(list,26,BarrierLegacy)(list,1,&legacy);
    METHOD(list,16,BarrierCopyTexture)(list,&to,0,0,0,&from,NULL);
    CHECK(METHOD(list,9,NoArg)(list)==S_OK);
    METHOD(queue,10,Execute)(queue,1,&list);
    mapped=NULL;
    CHECK(METHOD(dst,8,Map)(dst,0,&read,&mapped)==S_OK&&mapped);
    for(unsigned y=0;y<4;y++)for(unsigned x=0;x<4;x++){
        const unsigned char *p=(const unsigned char *)mapped+y*256+x*4;
        CHECK(p[0]==0&&p[1]==255&&p[2]==0&&p[3]==255);
    }
    METHOD(dst,9,Unmap)(dst,0,&written);
    CHECK(METHOD(list,10,ResetList)(list,alloc,NULL)==S_OK);
    CHECK(METHOD(list,9,NoArg)(list)==S_OK);
    CHECK(!METHOD(heap,2,Release)(heap));
    CHECK(!METHOD(image,2,Release)(image));
    CHECK(!METHOD(second,2,Release)(second));
    CHECK(!METHOD(dst,2,Release)(dst));
    CHECK(!METHOD(list,2,Release)(list));
    CHECK(!METHOD(alloc,2,Release)(alloc));
    FreeLibrary(xm);
    puts("V07 BARRIER146 CONTROL PASS invalid=5 mixed_dword=1 wait64=1 pixels=32 unified=1 no_wait=1");
    return 0;
}
/* Explicit hidden-sret ABI used by Xbox Device slot 25. */
typedef D3D12_RESOURCE_ALLOCATION_INFO *(WINAPI *NativeColorAllocation)(D3D12_RESOURCE_ALLOCATION_INFO *,void *,UINT,UINT,const D3D12_RESOURCE_DESC *);
static int native_color_control(void *dev,void *queue){
    const DXGI_FORMAT formats[2]={DXGI_FORMAT_A8_UNORM,DXGI_FORMAT_R16G16B16A16_FLOAT};
    const UINT widths[2]={3840,1280},heights[2]={2160,720},bytes[2]={1,8};
    const UINT flags[2]={0x00300001,0x00c00001};
    NativeColorAllocation query=METHOD(dev,25,NativeColorAllocation);
    D3D12_HEAP_PROPERTIES hp={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
    for(unsigned i=0;i<2;i++){
        D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=widths[i],.Height=heights[i],
            .DepthOrArraySize=1,.MipLevels=1,.Format=formats[i],.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN,
            .Flags=(D3D12_RESOURCE_FLAGS)flags[i]};
        D3D12_RESOURCE_ALLOCATION_INFO info={0};
        CHECK(query(&info,dev,1,1,&rd)==&info);
        CHECK(info.SizeInBytes!=UINT64_MAX&&info.SizeInBytes>=rd.Width*rd.Height*bytes[i]&&
            info.Alignment==65536&&info.SizeInBytes%info.Alignment==0);
        D3D12_RESOURCE_DESC invalid=rd;invalid.Flags=(D3D12_RESOURCE_FLAGS)(flags[i]|0x40000000u);
        D3D12_RESOURCE_ALLOCATION_INFO rejected={0};
        CHECK(query(&rejected,dev,1,1,&invalid)==&rejected&&rejected.SizeInBytes==UINT64_MAX);
        void *large=NULL;
        CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&rd,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,&large)==S_OK);
        CHECK(!METHOD(large,2,Release)(large));
        printf("V07 NATIVE_COLOR_EXACT PASS format=%u width=%u height=%u size=%llu alignment=%llu\n",
            (unsigned)formats[i],widths[i],heights[i],(unsigned long long)info.SizeInBytes,(unsigned long long)info.Alignment);
        rd.Width=4;rd.Height=4;
        void *image=NULL,*dst=NULL,*heap=NULL,*alloc=NULL,*list=NULL;
        CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&rd,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,&image)==S_OK);
        D3D12_HEAP_PROPERTIES readback=hp;readback.Type=D3D12_HEAP_TYPE_READBACK;
        D3D12_RESOURCE_DESC bd={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=1024,.Height=1,.DepthOrArraySize=1,.MipLevels=1,
            .SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
        CHECK(METHOD(dev,27,CreateRes)(dev,&readback,0,&bd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&dst)==S_OK);
        D3D12_DESCRIPTOR_HEAP_DESC hd={.Type=D3D12_DESCRIPTOR_HEAP_TYPE_RTV,.NumDescriptors=1};
        CHECK(METHOD(dev,14,BarrierCreateDescriptors)(dev,&hd,&IID_ID3D12DescriptorHeap,&heap)==S_OK);
        D3D12_CPU_DESCRIPTOR_HANDLE handle={.ptr=METHOD(heap,9,BarrierCpuHandle)(heap)};
        CHECK(handle.ptr);
        METHOD(dev,20,BarrierCreateRtv)(dev,image,NULL,handle);
        UINT ld[4]={D3D12_COMMAND_LIST_TYPE_DIRECT,0,1,0};
        CHECK(METHOD(dev,9,CreateAlloc)(dev,D3D12_COMMAND_LIST_TYPE_DIRECT,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
        CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
        const FLOAT alpha[4]={0,0.5f,0.25f,1};
        METHOD(list,52,BarrierClearRtv)(list,handle,alpha,0,NULL);
        D3D12_RESOURCE_BARRIER legacy={.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION};
        legacy.Transition.pResource=image;legacy.Transition.Subresource=UINT32_MAX;
        legacy.Transition.StateBefore=D3D12_RESOURCE_STATE_RENDER_TARGET;legacy.Transition.StateAfter=D3D12_RESOURCE_STATE_COPY_SOURCE;
        METHOD(list,26,BarrierLegacy)(list,1,&legacy);
        D3D12_TEXTURE_COPY_LOCATION from={.pResource=image,.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,.SubresourceIndex=0};
        D3D12_TEXTURE_COPY_LOCATION to={.pResource=dst,.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint={.Offset=0,.Footprint={.Format=formats[i],.Width=4,.Height=4,.Depth=1,.RowPitch=256}}};
        METHOD(list,16,BarrierCopyTexture)(list,&to,0,0,0,&from,NULL);
        CHECK(METHOD(list,9,NoArg)(list)==S_OK);
        METHOD(queue,10,Execute)(queue,1,&list);
        void *mapped=NULL;D3D12_RANGE read={0,1024},written={0,0};
        CHECK(METHOD(dst,8,Map)(dst,0,&read,&mapped)==S_OK&&mapped);
        const uint16_t half[4]={0,0x3800,0x3400,0x3c00};
        for(unsigned y=0;y<4;y++)for(unsigned x=0;x<4;x++){
            const unsigned char *p=(const unsigned char *)mapped+y*256+x*bytes[i];
            if(!i){CHECK(*p==255);}else{CHECK(!memcmp(p,half,sizeof(half)));}
        }
        METHOD(dst,9,Unmap)(dst,0,&written);
        CHECK(!METHOD(list,2,Release)(list));
        CHECK(!METHOD(alloc,2,Release)(alloc));
        CHECK(!METHOD(heap,2,Release)(heap));
        CHECK(!METHOD(image,2,Release)(image));
        CHECK(!METHOD(dst,2,Release)(dst));
        printf("V07 NATIVE_COLOR_READBACK PASS format=%u pixels=16\n",(unsigned)formats[i]);
    }
    puts("V07 NATIVE_COLOR CONTROL PASS exact=2 readback=32 invalid=2");
    return 0;
}
/* Cross-product qualification rather than title-specific dimensions.
 * Exercise the same native allocation/create/copy path for each format
 * and usage; shader execution is a different qualification gate. */
static int general_plane_control(void *dev,void *queue){
    const DXGI_FORMAT formats[]={DXGI_FORMAT_R32_UINT,DXGI_FORMAT_R32_SINT,
        DXGI_FORMAT_R16G16B16A16_FLOAT,DXGI_FORMAT_R32G32B32A32_FLOAT};
    const UINT texels[]={4,4,8,16};
    unsigned cases=0;
    for(unsigned f=0;f<4;f++)for(unsigned u=0;u<2;u++)for(unsigned extent=0;extent<2;extent++){
        UINT w=extent?129:257,h=extent?257:131,pitch=(w*texels[f]+255)&~255u;
        UINT bytes=pitch*h;
        D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=w,.Height=h,
            .DepthOrArraySize=1,.MipLevels=1,.Format=formats[f],.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN,
            .Flags=u?D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS:D3D12_RESOURCE_FLAG_NONE};
        D3D12_RESOURCE_ALLOCATION_INFO info={0};
        CHECK(METHOD(dev,25,NativeColorAllocation)(&info,dev,1,1,&rd)==&info);
        CHECK(info.SizeInBytes!=UINT64_MAX&&info.SizeInBytes>=rd.Width*h*texels[f]&&
            info.Alignment>=65536&&!(info.Alignment&(info.Alignment-1))&&info.SizeInBytes%info.Alignment==0);
        D3D12_RESOURCE_DESC invalid=rd;invalid.Flags=(D3D12_RESOURCE_FLAGS)((UINT)rd.Flags|0x40000000u);
        D3D12_RESOURCE_ALLOCATION_INFO bad={0};
        CHECK(METHOD(dev,25,NativeColorAllocation)(&bad,dev,1,1,&invalid)==&bad&&bad.SizeInBytes==UINT64_MAX);
        void *image=NULL,*upload=NULL,*readback=NULL,*alloc=NULL,*list=NULL;
        D3D12_HEAP_PROPERTIES hp={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
        CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&rd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&image)==S_OK);
        D3D12_RESOURCE_DESC bd={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=bytes,.Height=1,
            .DepthOrArraySize=1,.MipLevels=1,.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
        hp.Type=D3D12_HEAP_TYPE_UPLOAD;
        CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&bd,D3D12_RESOURCE_STATE_GENERIC_READ,NULL,&IID_ID3D12Resource,&upload)==S_OK);
        hp.Type=D3D12_HEAP_TYPE_READBACK;
        CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&bd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&readback)==S_OK);
        D3D12_RANGE empty={0,0},full={0,bytes};
        void *mapped=NULL;
        CHECK(METHOD(upload,8,Map)(upload,0,&empty,&mapped)==S_OK&&mapped);
        for(UINT i=0;i<bytes;i++)((uint8_t *)mapped)[i]=(uint8_t)((i*37u+f*17u+u*13u)%251u);
        METHOD(upload,9,Unmap)(upload,0,&full);
        UINT ld[4]={D3D12_COMMAND_LIST_TYPE_DIRECT,0,1,0};
        CHECK(METHOD(dev,9,CreateAlloc)(dev,D3D12_COMMAND_LIST_TYPE_DIRECT,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
        CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
        D3D12_TEXTURE_COPY_LOCATION native={.pResource=image,.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,.SubresourceIndex=0};
        D3D12_TEXTURE_COPY_LOCATION linear={.pResource=upload,.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint={.Offset=0,.Footprint={.Format=rd.Format,.Width=w,.Height=h,.Depth=1,.RowPitch=pitch}}};
        METHOD(list,16,BarrierCopyTexture)(list,&native,0,0,0,&linear,NULL);
        if(extent){
            // COPY_DEST -> shader or UAV, same-layout ordering, then COPY_SRC.
            // Exercise all three equivalent single-subresource encodings.
            TextureBarrier146 b={0x200,0x1000,0x400,u?0x10:0x80,8,u?3:6,image,{UINT32_MAX,0,0,0,0,0},0};
            BarrierGroup146 g={1,1,&b};Barrier146 barrier=METHOD(list,146,Barrier146);
            barrier(list,1,&g);
            b.sync_before=b.sync_after;b.access_before=b.access_after;b.layout_before=b.layout_after;
            b.subresources[0]=0;
            barrier(list,1,&g);
            b.sync_after=0x200;b.access_after=0x800;b.layout_after=7;
            b.subresources[1]=1;b.subresources[3]=1;b.subresources[5]=1;
            barrier(list,1,&g);
        }else{
            D3D12_RESOURCE_BARRIER b={.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION};
            b.Transition.pResource=image;b.Transition.Subresource=UINT32_MAX;
            b.Transition.StateBefore=D3D12_RESOURCE_STATE_COPY_DEST;
            b.Transition.StateAfter=u?D3D12_RESOURCE_STATE_UNORDERED_ACCESS:D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
            METHOD(list,26,BarrierLegacy)(list,1,&b);
            b.Transition.StateBefore=b.Transition.StateAfter;b.Transition.StateAfter=D3D12_RESOURCE_STATE_COPY_SOURCE;
            METHOD(list,26,BarrierLegacy)(list,1,&b);
        }
        linear.pResource=readback;
        METHOD(list,16,BarrierCopyTexture)(list,&linear,0,0,0,&native,NULL);
        CHECK(METHOD(list,9,NoArg)(list)==S_OK);
        METHOD(queue,10,Execute)(queue,1,&list);
        mapped=NULL;CHECK(METHOD(readback,8,Map)(readback,0,&full,&mapped)==S_OK&&mapped);
        for(UINT y=0;y<h;y++)for(UINT x=0;x<w*texels[f];x++){
            UINT i=y*pitch+x;
            CHECK(((const uint8_t *)mapped)[i]==(uint8_t)((i*37u+f*17u+u*13u)%251u));
        }
        METHOD(readback,9,Unmap)(readback,0,&empty);
        CHECK(!METHOD(list,2,Release)(list));
        CHECK(!METHOD(alloc,2,Release)(alloc));
        CHECK(!METHOD(image,2,Release)(image));
        CHECK(!METHOD(upload,2,Release)(upload));
        CHECK(!METHOD(readback,2,Release)(readback));
        cases++;
    }
    printf("V07 GENERAL_PLANE CONTROL PASS cases=%u formats=4 usages=2 extents=2 invalid=16 enhanced_cases=8\n",cases);
    return 0;
}
/* General native color usage matrix. No title-specific format/extent
 * admission: test distinct channel counts, representations and usage flags. */
static int general_color_control(void *dev,void *queue){
    const DXGI_FORMAT formats[]={DXGI_FORMAT_R8_UNORM,DXGI_FORMAT_R8G8_UNORM,
        DXGI_FORMAT_R16_FLOAT,DXGI_FORMAT_R32G32_FLOAT};
    const UINT texels[]={1,2,2,8};
    const UINT flags[]={1,5,9,13};
    const uint8_t expected[4][8]={{255},{255,0},{0,0x3c},{0,0,0x80,0x3f,0,0,0,0}};
    unsigned cases=0;
    for(unsigned f=0;f<4;f++)for(unsigned u=0;u<4;u++)for(unsigned extent=0;extent<2;extent++){
        UINT w=extent?129:257,h=extent?257:131,pitch=(w*texels[f]+255)&~255u,bytes=pitch*h;
        D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=w,.Height=h,
            .DepthOrArraySize=1,.MipLevels=1,.Format=formats[f],.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN,
            .Flags=(D3D12_RESOURCE_FLAGS)flags[u]};
        D3D12_RESOURCE_ALLOCATION_INFO info={0};
        CHECK(METHOD(dev,25,NativeColorAllocation)(&info,dev,1,1,&rd)==&info);
        CHECK(info.SizeInBytes!=UINT64_MAX&&info.SizeInBytes>=rd.Width*h*texels[f]&&info.Alignment>=65536);
        void *image=NULL,*dst=NULL,*heap=NULL,*alloc=NULL,*list=NULL;
        D3D12_HEAP_PROPERTIES hp={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
        CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&rd,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,&image)==S_OK);
        hp.Type=D3D12_HEAP_TYPE_READBACK;
        D3D12_RESOURCE_DESC bd={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=bytes,.Height=1,
            .DepthOrArraySize=1,.MipLevels=1,.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
        CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&bd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&dst)==S_OK);
        D3D12_DESCRIPTOR_HEAP_DESC hd={.Type=D3D12_DESCRIPTOR_HEAP_TYPE_RTV,.NumDescriptors=1};
        CHECK(METHOD(dev,14,BarrierCreateDescriptors)(dev,&hd,&IID_ID3D12DescriptorHeap,&heap)==S_OK);
        D3D12_CPU_DESCRIPTOR_HANDLE handle={.ptr=METHOD(heap,9,BarrierCpuHandle)(heap)};
        CHECK(handle.ptr);METHOD(dev,20,BarrierCreateRtv)(dev,image,NULL,handle);
        UINT ld[4]={D3D12_COMMAND_LIST_TYPE_DIRECT,0,1,0};
        CHECK(METHOD(dev,9,CreateAlloc)(dev,D3D12_COMMAND_LIST_TYPE_DIRECT,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
        CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
        const FLOAT red[4]={1,0,0,1};
        METHOD(list,52,BarrierClearRtv)(list,handle,red,0,NULL);
        D3D12_RESOURCE_BARRIER b={.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION};
        b.Transition.pResource=image;b.Transition.Subresource=UINT32_MAX;
        b.Transition.StateBefore=D3D12_RESOURCE_STATE_RENDER_TARGET;b.Transition.StateAfter=D3D12_RESOURCE_STATE_COPY_SOURCE;
        METHOD(list,26,BarrierLegacy)(list,1,&b);
        D3D12_TEXTURE_COPY_LOCATION native={.pResource=image,.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,.SubresourceIndex=0};
        D3D12_TEXTURE_COPY_LOCATION linear={.pResource=dst,.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint={.Offset=0,.Footprint={.Format=rd.Format,.Width=w,.Height=h,.Depth=1,.RowPitch=pitch}}};
        METHOD(list,16,BarrierCopyTexture)(list,&linear,0,0,0,&native,NULL);
        CHECK(METHOD(list,9,NoArg)(list)==S_OK);
        METHOD(queue,10,Execute)(queue,1,&list);
        void *mapped=NULL;D3D12_RANGE read={0,bytes},empty={0,0};
        CHECK(METHOD(dst,8,Map)(dst,0,&read,&mapped)==S_OK&&mapped);
        for(UINT y=0;y<h;y++)for(UINT x=0;x<w;x++){
            const uint8_t *p=(const uint8_t *)mapped+y*pitch+x*texels[f];
            CHECK(!memcmp(p,expected[f],texels[f]));
        }
        METHOD(dst,9,Unmap)(dst,0,&empty);
        CHECK(!METHOD(list,2,Release)(list));CHECK(!METHOD(alloc,2,Release)(alloc));
        CHECK(!METHOD(heap,2,Release)(heap));CHECK(!METHOD(image,2,Release)(image));CHECK(!METHOD(dst,2,Release)(dst));
        cases++;
    }
    printf("V07 GENERAL_COLOR CONTROL PASS cases=%u formats=4 usages=4 extents=2\n",cases);
    return 0;
}
static int base_control(Factory create){
    uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};
    void *dev=NULL;CHECK(create(NULL,params,&IID_ID3D12Device,&dev)==S_OK&&dev);
    UINT64 expected=0;
    for(unsigned i=0;i<2;i++){
        D3D12_COMMAND_LIST_TYPE type=i?D3D12_COMMAND_LIST_TYPE_COMPUTE:D3D12_COMMAND_LIST_TYPE_DIRECT;
        D3D12_COMMAND_QUEUE_DESC desc={.Type=type};
        void *q=NULL;CHECK(METHOD(dev,8,CreateQueue)(dev,&desc,&IID_ID3D12CommandQueue,&q)==S_OK&&q);
        UINT64 hz=0,repeat=UINT64_MAX,gpu=UINT64_MAX,cpu=UINT64_MAX;
        Frequency frequency=METHOD(q,16,Frequency);
        Calibration calibrate=METHOD(q,17,Calibration);
        CHECK(frequency(q,NULL)==E_POINTER&&frequency(q,&hz)==S_OK&&hz);
        CHECK(frequency(q,&repeat)==S_OK&&repeat==hz);
        if(!i)expected=hz;else CHECK(hz==expected);
        CHECK(calibrate(q,NULL,&cpu)==E_INVALIDARG&&cpu==UINT64_MAX);
        CHECK(calibrate(q,&gpu,&gpu)==E_INVALIDARG&&gpu==UINT64_MAX);
        LARGE_INTEGER before,after;
        CHECK(QueryPerformanceCounter(&before));
        HRESULT calibrated=calibrate(q,&gpu,&cpu);
        CHECK(QueryPerformanceCounter(&after));
        if(calibrated==S_OK)CHECK(cpu>=(UINT64)before.QuadPart&&cpu<=(UINT64)after.QuadPart);
        else CHECK(calibrated==E_NOTIMPL&&gpu==UINT64_MAX&&cpu==UINT64_MAX);
        CHECK(!query_control(dev,q,type,0));CHECK(!address_control(dev,q,type,0));
        if(!i&&getenv("WORMHOLE_TEST_TIMESTAMP_XMEM"))CHECK(!base_xmem_control(dev,q,type));
        if(getenv("WORMHOLE_TEST_TIMESTAMP_XMEM")||getenv("WORMHOLE_TEST_TIMESTAMP_REAL_VIRTUAL")||getenv("WORMHOLE_TEST_TIMESTAMP_FULL_VIRTUAL"))CHECK(!virtual_dword_control(dev,q,type));
        if(getenv("WORMHOLE_TEST_TIMESTAMP_WAIT64"))CHECK(!wait64_control(dev,q,type));
        if(!i&&getenv("WORMHOLE_TEST_BARRIER146"))CHECK(!barrier146_control(dev,q));
        if(!i&&getenv("WORMHOLE_TEST_NATIVE_COLOR"))CHECK(!native_color_control(dev,q));
        if(!i&&getenv("WORMHOLE_TEST_GENERAL_PLANE"))CHECK(!general_plane_control(dev,q));
        if(!i&&getenv("WORMHOLE_TEST_GENERAL_COLOR"))CHECK(!general_color_control(dev,q));
        CHECK(!METHOD(q,2,Release)(q));
    }
    CHECK(!METHOD(dev,2,Release)(dev));
    if(getenv("WORMHOLE_TEST_TIMESTAMP_AUTO_VIRTUAL")){
        CHECK(getenv("WORMHOLE_TEST_TIMESTAMP_FULL_VIRTUAL"));
        puts("V07 GPU AUTO VIRTUAL PASS explicit_enable=0 queues=2");
    }
    puts("V07 PRODUCTION BASE TIMESTAMP PASS queues=2 query=2 address=2");
    return 0;
}
/* Independent retail Device11 addressed attachment and SRV control.
 * The record is a GFX10 T# key, not the Vulkan component mapping. */
typedef HRESULT (WINAPI *NativeColorPlaceLayout)(void *,UINT64,const D3D12_RESOURCE_DESC *,UINT,const D3D12_CLEAR_VALUE *,const GUID *,void **);
typedef void (WINAPI *NativeColorSrv)(void *,void *,const D3D12_SHADER_RESOURCE_VIEW_DESC *,D3D12_CPU_DESCRIPTOR_HANDLE);
static int native_color_srv_control(Factory create){
    HMODULE xm=LoadLibraryW(L"xmem.dll");CHECK(xm);
    uint32_t params[18]={[0]=0x20004,[2]=0x100000,[9]=1,[10]=1,[15]=0x20};
    void *dev=NULL;CHECK(create(NULL,params,&device11,&dev)==S_OK&&dev);
    for(unsigned i=0;i<2;i++){
        D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=i?1280:3840,.Height=i?720:2160,
            .DepthOrArraySize=1,.MipLevels=1,.Format=i?DXGI_FORMAT_R16G16B16A16_FLOAT:DXGI_FORMAT_A8_UNORM,
            .SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN,
            .Flags=(D3D12_RESOURCE_FLAGS)(i?0x00c00001u:0x00300001u)};
        D3D12_RESOURCE_ALLOCATION_INFO info={0};
        CHECK(METHOD(dev,25,NativeColorAllocation)(&info,dev,1,1,&rd)==&info);
        CHECK(info.SizeInBytes==(i?7864320u:8388608u)&&info.Alignment==65536);
        void *base=VirtualAlloc(NULL,(SIZE_T)info.SizeInBytes,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);
        CHECK(base&&((uintptr_t)base%info.Alignment)==0);
        void *image=NULL,*heap=NULL;
        CHECK(METHOD(dev,133,NativeColorPlaceLayout)(dev,(uintptr_t)base,&rd,6,NULL,&IID_ID3D12Resource,&image)==S_OK&&image);
        D3D12_DESCRIPTOR_HEAP_DESC hd={.Type=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,.NumDescriptors=3};
        CHECK(METHOD(dev,14,BarrierCreateDescriptors)(dev,&hd,&IID_ID3D12DescriptorHeap,&heap)==S_OK);
        D3D12_CPU_DESCRIPTOR_HANDLE h={.ptr=METHOD(heap,9,BarrierCpuHandle)(heap)};
        CHECK(h.ptr);
        D3D12_SHADER_RESOURCE_VIEW_DESC sd={.Format=rd.Format,.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE2D,
            .Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,.Texture2D={.MipLevels=1}};
        NativeColorSrv srv=METHOD(dev,18,NativeColorSrv);
        srv(dev,image,&sd,h);
        uint32_t first[8];memcpy(first,(const void *)h.ptr,sizeof(first));
        CHECK(first[0]&&((first[1]>>20)&511)==(i?71u:1u));
        CHECK((first[3]>>28)==9&&(first[3]&4095)==(i?(4u|(5u<<3)|(6u<<6)|(7u<<9)):(4u<<9)));
        D3D12_CPU_DESCRIPTOR_HANDLE h2={.ptr=h.ptr+32};
        srv(dev,image,&sd,h2);
        CHECK(!memcmp(first,(const void *)h2.ptr,sizeof(first)));
        sd.Shader4ComponentMapping=0x1000u|3u|(4u<<3)|(5u<<6)|(3u<<9);
        D3D12_CPU_DESCRIPTOR_HANDLE h3={.ptr=h.ptr+64};
        srv(dev,image,&sd,h3);
        uint32_t custom[8];memcpy(custom,(const void *)h3.ptr,sizeof(custom));
        UINT a=i?7u:4u;
        CHECK(custom[0]==first[0]&&(custom[3]&4095)==(a|(1u<<6)|(a<<9)));
        CHECK(memcmp(first,custom,sizeof(first)));
        CHECK(!METHOD(heap,2,Release)(heap));
        CHECK(!METHOD(image,2,Release)(image));
        CHECK(VirtualFree(base,0,MEM_RELEASE));
        printf("V07 NATIVE_COLOR_SRV PASS format=%u addressed=1 default=1 custom=1 reuse=1\n",(unsigned)rd.Format);
    }
    CHECK(!METHOD(dev,2,Release)(dev));
    FreeLibrary(xm);
    puts("V07 NATIVE_COLOR_SRV CONTROL PASS formats=2 addressed=2 views=4 reuse=2");
    return 0;
}
/* Title-observed slot 25 -> slot 133 -> native view registration.
 * No CPU-visible tile aliasing or GPU shader execution is claimed. */
typedef void (WINAPI *AddressedColorUav)(void *,void *,void *,const D3D12_UNORDERED_ACCESS_VIEW_DESC *,D3D12_CPU_DESCRIPTOR_HANDLE);
static int addressed_color_control(Factory create){
    HMODULE xm=LoadLibraryW(L"xmem.dll");CHECK(xm);
    uint32_t params[18]={[0]=0x20004,[2]=0x100000,[9]=1,[10]=1,[15]=0x20};
    void *dev=NULL;CHECK(create(NULL,params,&device11,&dev)==S_OK&&dev);
    for(unsigned i=0;i<2;i++){
        D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=i?2560:2048,.Height=i?1440:2048,
            .DepthOrArraySize=1,.MipLevels=1,.Format=i?DXGI_FORMAT_R16G16B16A16_FLOAT:DXGI_FORMAT_B8G8R8A8_UNORM,
            .SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN,
            .Flags=(D3D12_RESOURCE_FLAGS)(i?0x00300005u:0x00300001u)};
        D3D12_RESOURCE_ALLOCATION_INFO info={0};
        NativeColorAllocation query=METHOD(dev,25,NativeColorAllocation);
        CHECK(query(&info,dev,1,1,&rd)==&info);
        CHECK(info.SizeInBytes!=UINT64_MAX&&info.SizeInBytes>=rd.Width*rd.Height*(i?8u:4u)&&
            info.Alignment>=65536&&!(info.Alignment&(info.Alignment-1))&&info.SizeInBytes%info.Alignment==0);
        D3D12_RESOURCE_DESC invalid=rd;invalid.Flags=(D3D12_RESOURCE_FLAGS)((UINT)rd.Flags|0x40000000u);
        D3D12_RESOURCE_ALLOCATION_INFO rejected={0};
        CHECK(query(&rejected,dev,1,1,&invalid)==&rejected&&rejected.SizeInBytes==UINT64_MAX);
        void *base=VirtualAlloc(NULL,(SIZE_T)info.SizeInBytes,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);
        CHECK(base&&((uintptr_t)base%info.Alignment)==0);
        void *image=NULL,*heap=NULL,*bad=NULL;
        NativeColorPlaceLayout place=METHOD(dev,133,NativeColorPlaceLayout);
        UINT layout=i?3:6;
        CHECK(FAILED(place(dev,(uintptr_t)base+1,&rd,layout,NULL,&IID_ID3D12Resource,&bad))&&!bad);
        CHECK(place(dev,(uintptr_t)base,&rd,layout,NULL,&IID_ID3D12Resource,&image)==S_OK&&image);
        CHECK(FAILED(place(dev,(uintptr_t)base,&rd,layout,NULL,&IID_ID3D12Resource,&bad))&&!bad);
        if(!i)CHECK(FAILED(place(dev,(uintptr_t)base,&rd,3,NULL,&IID_ID3D12Resource,&bad))&&!bad);
        D3D12_DESCRIPTOR_HEAP_DESC hd={.Type=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,.NumDescriptors=2};
        CHECK(METHOD(dev,14,BarrierCreateDescriptors)(dev,&hd,&IID_ID3D12DescriptorHeap,&heap)==S_OK);
        D3D12_CPU_DESCRIPTOR_HANDLE h={.ptr=METHOD(heap,9,BarrierCpuHandle)(heap)};
        CHECK(h.ptr);
        D3D12_SHADER_RESOURCE_VIEW_DESC sd={.Format=rd.Format,.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE2D,
            .Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,.Texture2D={.MipLevels=1}};
        METHOD(dev,18,NativeColorSrv)(dev,image,&sd,h);
        uint32_t record[8];memcpy(record,(const void *)h.ptr,sizeof(record));
        CHECK(record[0]&&((record[1]>>20)&511)==(i?71u:56u));
        CHECK((record[3]>>28)==9&&(record[3]&4095)==(i?(4u|(5u<<3)|(6u<<6)|(7u<<9)):(6u|(5u<<3)|(4u<<6)|(7u<<9))));
        if(i){
            D3D12_UNORDERED_ACCESS_VIEW_DESC ud={.Format=rd.Format,.ViewDimension=D3D12_UAV_DIMENSION_TEXTURE2D};
            D3D12_CPU_DESCRIPTOR_HANDLE uh={.ptr=h.ptr+32};
            METHOD(dev,19,AddressedColorUav)(dev,image,NULL,&ud,uh);
            CHECK(!memcmp(record,(const void *)uh.ptr,sizeof(record)));
        }
        CHECK(!METHOD(heap,2,Release)(heap));
        CHECK(!METHOD(image,2,Release)(image));
        /* Retirement must remove the address ownership entry. */
        CHECK(place(dev,(uintptr_t)base,&rd,layout,NULL,&IID_ID3D12Resource,&image)==S_OK&&image);
        CHECK(!METHOD(image,2,Release)(image));
        CHECK(VirtualFree(base,0,MEM_RELEASE));
        printf("V07 ADDRESSED_COLOR CONTROL format=%u width=%u height=%u size=%llu alignment=%llu layout=%u srv=1 uav=%u reuse=1\n",
            (unsigned)rd.Format,(unsigned)rd.Width,rd.Height,(unsigned long long)info.SizeInBytes,(unsigned long long)info.Alignment,layout,i);
    }
    CHECK(!METHOD(dev,2,Release)(dev));FreeLibrary(xm);
    puts("V07 ADDRESSED_COLOR CONTROL PASS exact=2 srv=2 uav=1 invalid=7 reuse=2");
    return 0;
}
/* DESC1 and INFO1 use the measured Xbox x64 slot 108 ABI. */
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
} MicrotileDesc1;
typedef struct {UINT64 Offset,Alignment,SizeInBytes;} MicrotileInfo1;
_Static_assert(sizeof(MicrotileDesc1)==64&&sizeof(MicrotileInfo1)==24,"microtile info2 ABI");
typedef D3D12_RESOURCE_ALLOCATION_INFO *(WINAPI *MicrotileQuery2)(D3D12_RESOURCE_ALLOCATION_INFO *,void *,UINT,UINT,const MicrotileDesc1 *,MicrotileInfo1 *);
static int microtile_query_control(Factory create){
    uint32_t params[18]={[0]=0x20004,[2]=0x100000,[9]=1,[10]=1,[15]=0x20};
    void *dev=NULL;CHECK(create(NULL,params,&device11,&dev)==S_OK&&dev);
    D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=1280,.Height=720,
        .DepthOrArraySize=1,.MipLevels=1,.Format=DXGI_FORMAT_R32_UINT,.SampleDesc={1,0},
        .Layout=(D3D12_TEXTURE_LAYOUT)258,.Flags=(D3D12_RESOURCE_FLAGS)0x00300004u};
    NativeColorAllocation query=METHOD(dev,25,NativeColorAllocation);
    D3D12_RESOURCE_ALLOCATION_INFO info={0};
    CHECK(query(&info,dev,1,1,&rd)==&info);
    CHECK(info.SizeInBytes==3686400&&info.Alignment==256);
    for(unsigned i=0;i<8;i++){
        D3D12_RESOURCE_DESC invalid=rd;
        switch(i){case 0:invalid.Width=0;break;case 1:invalid.Format=DXGI_FORMAT_R32_TYPELESS;break;
            case 2:invalid.Layout=(D3D12_TEXTURE_LAYOUT)259;break;case 3:invalid.Flags=(D3D12_RESOURCE_FLAGS)0x00300005u;break;
            case 4:invalid.Alignment=4096;break;case 5:invalid.DepthOrArraySize=0;break;
            case 6:invalid.MipLevels=16;break;default:invalid.SampleDesc.Quality=1;break;}
        D3D12_RESOURCE_ALLOCATION_INFO bad={0};
        CHECK(query(&bad,dev,1,1,&invalid)==&bad&&bad.SizeInBytes==UINT64_MAX&&bad.Alignment==0);
    }
    MicrotileDesc1 batch[2]={{.Dimension=rd.Dimension,.Width=9,.Height=9,.DepthOrArraySize=1,.MipLevels=1,
        .Format=rd.Format,.SampleDesc={1,0},.Layout=rd.Layout,.Flags=rd.Flags},
        {.Dimension=rd.Dimension,.Width=1280,.Height=720,.DepthOrArraySize=1,.MipLevels=1,
        .Format=rd.Format,.SampleDesc={1,0},.Layout=rd.Layout,.Flags=rd.Flags}};
    MicrotileInfo1 details[2]={{0}};
    MicrotileQuery2 query2=METHOD(dev,108,MicrotileQuery2);
    CHECK(query2(&info,dev,1,2,batch,details)==&info);
    CHECK(info.SizeInBytes==3687424&&info.Alignment==256);
    CHECK(details[0].Offset==0&&details[0].Alignment==256&&details[0].SizeInBytes==1024);
    CHECK(details[1].Offset==1024&&details[1].Alignment==256&&details[1].SizeInBytes==3686400);
    void *base=VirtualAlloc(NULL,3686400,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);
    CHECK(base);
    void *image=NULL;
    /* A sampled-only microtile must not be admitted as a UAV. */
    D3D12_RESOURCE_DESC sampled=rd;sampled.Format=DXGI_FORMAT_R9G9B9E5_SHAREDEXP;sampled.Flags=(D3D12_RESOURCE_FLAGS)0x00300000u;
    CHECK(METHOD(dev,133,NativeColorPlaceLayout)(dev,(uintptr_t)base,&sampled,3,NULL,&IID_ID3D12Resource,&image)==E_NOTIMPL&&!image);
    D3D12_HEAP_PROPERTIES hp={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
    CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&rd,D3D12_RESOURCE_STATE_UNORDERED_ACCESS,NULL,&IID_ID3D12Resource,&image)==E_NOTIMPL&&!image);
    CHECK(VirtualFree(base,0,MEM_RELEASE));
    CHECK(!METHOD(dev,2,Release)(dev));
    puts("V07 MICROTILE CONTROL PASS size=3686400 alignment=256 info2=2 invalid=8 creation_rejected=2");
    return 0;
}
/* Verify guest address SRV encoding and native view creation independently.
 * The address descriptor is metadata only; no shader access is claimed. */
typedef struct {
    D3D12_SHADER_RESOURCE_VIEW_DESC view;
    uint64_t address;
} PackedHdrAddressSrv;
_Static_assert(offsetof(PackedHdrAddressSrv,address)==0x28,"address SRV ABI");
typedef void (WINAPI *PackedHdrSrv)(void *,const D3D12_RESOURCE_DESC *,const PackedHdrAddressSrv *,D3D12_CPU_DESCRIPTOR_HANDLE);
static int packed_hdr_address_control(void *dev){
    for(unsigned micro=0;micro<=1;micro++){
    D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=micro?1280:3,.Height=micro?720:2,
        .DepthOrArraySize=1,.MipLevels=1,.Format=DXGI_FORMAT_R9G9B9E5_SHAREDEXP,.SampleDesc={1,0},
        .Layout=(D3D12_TEXTURE_LAYOUT)(micro?258:261),.Flags=(D3D12_RESOURCE_FLAGS)0x00300000u};
    D3D12_RESOURCE_ALLOCATION_INFO info={0};
    CHECK(METHOD(dev,25,NativeColorAllocation)(&info,dev,1,1,&rd)==&info);
    CHECK(info.SizeInBytes==(micro?3686400:4096)&&info.Alignment==(micro?256:4096));
    void *allocation=VirtualAlloc(NULL,info.SizeInBytes+256,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);
    CHECK(allocation);
    void *base=(unsigned char *)allocation+(micro?256:0);
    CHECK(((uintptr_t)base%info.Alignment)==0&&(uintptr_t)base<(UINT64_C(1)<<48));
    if(micro)CHECK((uintptr_t)base%4096!=0);
    void *heap=NULL,*image=NULL;
    D3D12_DESCRIPTOR_HEAP_DESC hd={.Type=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,.NumDescriptors=2};
    CHECK(METHOD(dev,14,BarrierCreateDescriptors)(dev,&hd,&IID_ID3D12DescriptorHeap,&heap)==S_OK&&heap);
    D3D12_CPU_DESCRIPTOR_HANDLE handle={.ptr=METHOD(heap,9,BarrierCpuHandle)(heap)};
    CHECK(handle.ptr);
    PackedHdrAddressSrv sd={.view={.Format=rd.Format,.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE2D,
        .Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,.Texture2D={.MipLevels=1}},.address=(uintptr_t)base};
    METHOD(dev,70,PackedHdrSrv)(dev,&rd,&sd,handle);
    uint32_t words[8];memcpy(words,(const void *)handle.ptr,sizeof(words));
    CHECK(words[0]==(uint32_t)(sd.address>>8)&&((words[1]>>20)&511u)==132u);
    CHECK((words[3]>>28)==9u&&(words[3]&4095u)==(4u|(5u<<3)|(6u<<6)|(1u<<9)));
    CHECK(((words[3]>>20)&31u)==(micro?2u:5u));
    CHECK(METHOD(dev,44,CreateAddressed)(dev,(uintptr_t)base,&rd,D3D12_RESOURCE_STATE_COPY_SOURCE,NULL,&IID_ID3D12Resource,&image)==S_OK&&image);
    D3D12_CPU_DESCRIPTOR_HANDLE native={.ptr=handle.ptr+32};
    METHOD(dev,18,NativeColorSrv)(dev,image,&sd.view,native);
    memcpy(words,(const void *)native.ptr,sizeof(words));
    CHECK(words[0]&&((words[1]>>20)&511u)==132u);
    CHECK((words[3]&4095u)==(4u|(5u<<3)|(6u<<6)|(1u<<9)));
    CHECK(!METHOD(heap,2,Release)(heap));
    CHECK(!METHOD(image,2,Release)(image));
    CHECK(VirtualFree(allocation,0,MEM_RELEASE));
    if(micro)puts("V07 GUEST PACKED_HDR_MICROTILE PASS width=1280 height=720 bytes=3686400 alignment=256 swizzle=2");
    }
    puts("V07 GUEST PACKED_HDR PASS format=67 encoding=132 alpha=one");
    return 0;
}
/* The guest-side test is independent of the host's XG copy planner. */
/* Matrix crosses the guest ABI and RPC boundary. Keep shapes outside legacy
 * single-tile profiles, and test accepted as well as invalid requests. */
static int general_xg_abi_matrix(void *dev){
    static const struct {UINT format,bytes,xg,storage;} formats[]={
#define WH_FORMAT(dxgi,vk,extent,gfx,channels,execution,xg,general,clear,storage) {dxgi,extent,xg,storage},
#include "../../../guest/retail-formats.def"
#undef WH_FORMAT
    };
    UINT accepted=0,rejected=0;
    for(unsigned f=0;f<sizeof(formats)/sizeof(formats[0]);f++){
        for(UINT layout=256;layout<=261;layout++){
            if(layout==259||layout==260)continue;
            for(unsigned shape=0;shape<2;shape++){
                for(unsigned flag=0;flag<3;flag++){
                    const UINT flags[]={0x00300000u,0x00300004u,0x80300004u};
                    const UINT w=shape?2560:33,h=shape?1440:19,mips=shape?6:3,layers=shape?1:3;
                    D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=w,.Height=h,
                        .DepthOrArraySize=(UINT16)layers,.MipLevels=(UINT16)mips,.Format=(DXGI_FORMAT)formats[f].format,
                        .SampleDesc={1,0},.Layout=(D3D12_TEXTURE_LAYOUT)layout,.Flags=(D3D12_RESOURCE_FLAGS)flags[flag]};
                    D3D12_RESOURCE_ALLOCATION_INFO result={0};
                    CHECK(METHOD(dev,25,NativeColorAllocation)(&result,dev,1,1,&rd)==&result);
                    const int valid=formats[f].xg&&(flag==0||(flag==1&&layout!=261&&formats[f].storage));
                    if(!valid){CHECK(result.SizeInBytes==UINT64_MAX&&result.Alignment==0);rejected++;continue;}
                    uint64_t minimum=0,expected=0;
                    UINT tw=0,th=0;
                    switch(formats[f].bytes){case 1:tw=16;th=16;break;case 2:tw=16;th=8;break;case 4:tw=8;th=8;break;case 8:tw=8;th=4;break;case 16:tw=4;th=4;break;default:CHECK(0);}
                    for(UINT m=0;m<mips;m++){
                        UINT mw=w>>m,mh=h>>m,scale=1u<<m;
                        minimum+=(uint64_t)(mw?mw:1)*(mh?mh:1)*formats[f].bytes*layers;
                        expected+=(uint64_t)((w+scale*tw-1)/(scale*tw))*((h+scale*th-1)/(scale*th))*256*layers;
                    }
                    const UINT align=layout==261?4096:256;
                    CHECK(result.SizeInBytes!=UINT64_MAX&&result.SizeInBytes>=minimum&&result.Alignment==align&&result.SizeInBytes%align==0);
                    if(layout==257||layout==258)CHECK(result.SizeInBytes==expected);
                    accepted++;
                }
            }
        }
    }
    CHECK(accepted+rejected==44*4*2*3);
    printf("G02 GUEST_XG_MATRIX PASS accepted=%u rejected=%u total=%u\n",accepted,rejected,accepted+rejected);
    return 0;
}
static int generic_mip_guest_control(void *dev,void *queue){
#if defined(WH_ENABLE_FLOAT_ATTACHMENT_CONTROL) && WH_ENABLE_FLOAT_ATTACHMENT_CONTROL == 1
    const unsigned modes=3;
#else
    const unsigned modes=2;
#endif
    for(unsigned mode=0;mode<modes;mode++){
    const unsigned addressed=mode==1,native=mode==2;
    D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=33,.Height=19,
        .DepthOrArraySize=2,.MipLevels=6,.Format=DXGI_FORMAT_R8G8B8A8_UNORM,.SampleDesc={1,0},
        .Layout=(D3D12_TEXTURE_LAYOUT)258,.Flags=(D3D12_RESOURCE_FLAGS)0x00300000u};
    D3D12_HEAP_PROPERTIES hp={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
    void *src=NULL,*dst=NULL,*upload=NULL,*readback=NULL,*alloc=NULL,*list=NULL,*heap=NULL;
    unsigned char *src_alloc=NULL,*dst_alloc=NULL;
    if(native)rd.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN;
    D3D12_RESOURCE_ALLOCATION_INFO info={0};
    CHECK(METHOD(dev,25,NativeColorAllocation)(&info,dev,1,1,&rd)==&info);
    if(native){CHECK(info.SizeInBytes!=UINT64_MAX&&info.Alignment>=65536&&info.SizeInBytes%info.Alignment==0);}
    else CHECK(info.SizeInBytes<65536&&info.Alignment==256);
    if(addressed){
        src_alloc=VirtualAlloc(NULL,(SIZE_T)info.SizeInBytes+512,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);
        dst_alloc=VirtualAlloc(NULL,(SIZE_T)info.SizeInBytes+512,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);
        CHECK(src_alloc&&dst_alloc);memset(src_alloc,0x51,(SIZE_T)info.SizeInBytes+512);memset(dst_alloc,0xa7,(SIZE_T)info.SizeInBytes+512);
        void *bad=NULL;
        CHECK(METHOD(dev,44,CreateAddressed)(dev,(uintptr_t)src_alloc+256,&rd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&src)==S_OK&&src);
        CHECK(FAILED(METHOD(dev,44,CreateAddressed)(dev,(uintptr_t)src_alloc+256,&rd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&bad))&&!bad);
        CHECK(METHOD(dev,44,CreateAddressed)(dev,(uintptr_t)dst_alloc+256,&rd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&dst)==S_OK&&dst);
    }else{
        CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&rd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&src)==S_OK&&src);
        CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&rd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&dst)==S_OK&&dst);
    }
    D3D12_RESOURCE_DESC bd={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=12*8192,.Height=1,.DepthOrArraySize=1,.MipLevels=1,
        .SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    hp.Type=D3D12_HEAP_TYPE_UPLOAD;
    CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&bd,D3D12_RESOURCE_STATE_GENERIC_READ,NULL,&IID_ID3D12Resource,&upload)==S_OK);
    hp.Type=D3D12_HEAP_TYPE_READBACK;
    CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&bd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&readback)==S_OK);
    D3D12_RANGE empty={0,0},all={0,12*8192};
    void *mapped=NULL;CHECK(METHOD(upload,8,Map)(upload,0,&empty,&mapped)==S_OK&&mapped);
    for(UINT sub=0;sub<12;sub++)memset((unsigned char *)mapped+sub*8192,(int)(sub+17),8192);
    METHOD(upload,9,Unmap)(upload,0,&all);
    CHECK(METHOD(dev,9,CreateAlloc)(dev,D3D12_COMMAND_LIST_TYPE_DIRECT,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
    UINT ld[4]={D3D12_COMMAND_LIST_TYPE_DIRECT,0,1,0};
    CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
    for(UINT sub=0;sub<12;sub++){
        UINT w=33>>(sub%6),h=19>>(sub%6);if(!w)w=1;if(!h)h=1;
        D3D12_TEXTURE_COPY_LOCATION a={.pResource=upload,.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint={.Offset=sub*8192,.Footprint={.Format=rd.Format,.Width=w,.Height=h,.Depth=1,.RowPitch=256}}};
        D3D12_TEXTURE_COPY_LOCATION b={.pResource=src,.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,.SubresourceIndex=sub};
        METHOD(list,16,BarrierCopyTexture)(list,&b,0,0,0,&a,NULL);
    }
    D3D12_RESOURCE_BARRIER tr={.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION};
    tr.Transition.Subresource=UINT32_MAX;tr.Transition.StateBefore=D3D12_RESOURCE_STATE_COPY_DEST;tr.Transition.StateAfter=D3D12_RESOURCE_STATE_COPY_SOURCE;
    tr.Transition.pResource=src;METHOD(list,26,BarrierLegacy)(list,1,&tr);
    for(UINT sub=0;sub<12;sub++){
        D3D12_TEXTURE_COPY_LOCATION a={.pResource=src,.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,.SubresourceIndex=sub};
        D3D12_TEXTURE_COPY_LOCATION b={.pResource=dst,.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,.SubresourceIndex=sub};
        METHOD(list,16,BarrierCopyTexture)(list,&b,0,0,0,&a,NULL);
    }
    tr.Transition.pResource=dst;METHOD(list,26,BarrierLegacy)(list,1,&tr);
    for(UINT sub=0;sub<12;sub++){
        UINT w=33>>(sub%6),h=19>>(sub%6);if(!w)w=1;if(!h)h=1;
        D3D12_TEXTURE_COPY_LOCATION a={.pResource=dst,.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,.SubresourceIndex=sub};
        D3D12_TEXTURE_COPY_LOCATION b={.pResource=readback,.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint={.Offset=sub*8192,.Footprint={.Format=rd.Format,.Width=w,.Height=h,.Depth=1,.RowPitch=256}}};
        METHOD(list,16,BarrierCopyTexture)(list,&b,0,0,0,&a,NULL);
    }
    CHECK(METHOD(list,9,NoArg)(list)==S_OK);METHOD(queue,10,Execute)(queue,1,&list);
    CHECK(METHOD(readback,8,Map)(readback,0,&all,&mapped)==S_OK&&mapped);
    for(UINT sub=0;sub<12;sub++){
        UINT w=33>>(sub%6),h=19>>(sub%6);if(!w)w=1;if(!h)h=1;
        for(UINT y=0;y<h;y++)for(UINT x=0;x<w*4;x++)CHECK(((unsigned char *)mapped)[sub*8192+y*256+x]==sub+17);
    }
    METHOD(readback,9,Unmap)(readback,0,&empty);
    D3D12_DESCRIPTOR_HEAP_DESC hd={.Type=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,.NumDescriptors=2};
    CHECK(METHOD(dev,14,BarrierCreateDescriptors)(dev,&hd,&IID_ID3D12DescriptorHeap,&heap)==S_OK);
    D3D12_CPU_DESCRIPTOR_HANDLE handle={.ptr=METHOD(heap,9,BarrierCpuHandle)(heap)};
    D3D12_SHADER_RESOURCE_VIEW_DESC view={.Format=rd.Format,.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE2DARRAY,
        .Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,.Texture2DArray={.MipLevels=6,.ArraySize=2}};
    METHOD(dev,18,NativeColorSrv)(dev,dst,&view,handle);
    view.Texture2DArray.MostDetailedMip=2;view.Texture2DArray.MipLevels=2;
    D3D12_CPU_DESCRIPTOR_HANDLE second={.ptr=handle.ptr+32};
    METHOD(dev,18,NativeColorSrv)(dev,dst,&view,second);
    CHECK(memcmp((const void *)handle.ptr,(const void *)second.ptr,32)!=0);
    CHECK(!METHOD(heap,2,Release)(heap));CHECK(!METHOD(list,2,Release)(list));CHECK(!METHOD(alloc,2,Release)(alloc));
    CHECK(!METHOD(src,2,Release)(src));CHECK(!METHOD(dst,2,Release)(dst));CHECK(!METHOD(upload,2,Release)(upload));CHECK(!METHOD(readback,2,Release)(readback));
    if(addressed){
        size_t span[6],offset[6],stride=0;
        for(int m=5;m>=0;m--){
            UINT scale=1u<<m,tw=(33+scale*8-1)/(scale*8),th=(19+scale*8-1)/(scale*8);
            offset[m]=stride;span[m]=(size_t)tw*th*256;stride+=span[m];
        }
        CHECK(2*stride==info.SizeInBytes);
        unsigned char *expected=malloc((size_t)info.SizeInBytes+512);CHECK(expected);
        memset(expected,0xa7,(size_t)info.SizeInBytes+512);
        for(UINT sub=0;sub<12;sub++){
            UINT m=sub%6,w=33>>m,h=19>>m,scale=1u<<m,tw=(33+scale*8-1)/(scale*8);
            if(!w)w=1;
            if(!h)h=1;
            for(UINT y=0;y<h;y++)for(UINT x=0;x<w;x++){
                size_t at=256+(sub/6)*stride+offset[m]+((y/8)*tw+x/8)*256+((x&3)<<2)+((x&4)<<4)+((y&3)<<4)+((y&4)<<5);
                memset(expected+at,sub+17,4);
            }
        }
        CHECK(!memcmp(expected,dst_alloc,(size_t)info.SizeInBytes+512));
        free(expected);CHECK(VirtualFree(src_alloc,0,MEM_RELEASE)&&VirtualFree(dst_alloc,0,MEM_RELEASE));
        puts("G05 GUEST_PROJECTED_MIP PASS subresources=12 padding=preserved overlap=rejected");
    }else if(native)puts("P0 GUEST_NATIVE_MIP PASS subresources=12 views=2");
    else puts("G03 GUEST_MIP_PLANE PASS subresources=12 views=2");
    }
    return 0;
}
#if defined(WH_ENABLE_OPAQUE_DEPTH_HINT) && WH_ENABLE_OPAQUE_DEPTH_HINT == 1
static int structured_buffer_view_control(void *dev){
    const UINT strides[]={4,12,32,180,320,2048};
    D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=460800,.Height=1,
        .DepthOrArraySize=1,.MipLevels=1,.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        .Flags=D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS};
    void *base=VirtualAlloc(NULL,(SIZE_T)rd.Width,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);
    CHECK(base);void *buffer=NULL,*heap=NULL;
    CHECK(METHOD(dev,133,NativeColorPlaceLayout)(dev,(uintptr_t)base,&rd,UINT32_MAX,NULL,&IID_ID3D12Resource,&buffer)==S_OK&&buffer);
    D3D12_DESCRIPTOR_HEAP_DESC dh={.Type=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,.NumDescriptors=2};
    CHECK(METHOD(dev,14,BarrierCreateDescriptors)(dev,&dh,&IID_ID3D12DescriptorHeap,&heap)==S_OK&&heap);
    D3D12_CPU_DESCRIPTOR_HANDLE sh={.ptr=METHOD(heap,9,BarrierCpuHandle)(heap)},uh={.ptr=sh.ptr+32};
    CHECK(sh.ptr);
    for(unsigned i=0;i<sizeof(strides)/sizeof(strides[0]);i++){
        UINT stride=strides[i],first=i?1:0,n=i?3:115200;
        D3D12_SHADER_RESOURCE_VIEW_DESC sd={.Format=DXGI_FORMAT_UNKNOWN,.ViewDimension=D3D12_SRV_DIMENSION_BUFFER,
            .Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,.Buffer={.FirstElement=first,.NumElements=n,.StructureByteStride=stride}};
        D3D12_UNORDERED_ACCESS_VIEW_DESC ud={.Format=DXGI_FORMAT_UNKNOWN,.ViewDimension=D3D12_UAV_DIMENSION_BUFFER,
            .Buffer={.FirstElement=first,.NumElements=n,.StructureByteStride=stride}};
        METHOD(dev,18,NativeColorSrv)(dev,buffer,&sd,sh);
        METHOD(dev,19,AddressedColorUav)(dev,buffer,NULL,&ud,uh);
        uint64_t addr=(uintptr_t)base+(uint64_t)first*stride;
        uint32_t expected[8]={(uint32_t)addr,(uint32_t)(addr>>32)|(stride<<16),n,0x01016fac};
        CHECK(!memcmp((const void *)sh.ptr,expected,32)&&!memcmp((const void *)uh.ptr,expected,32));
    }
    CHECK(!METHOD(heap,2,Release)(heap));CHECK(!METHOD(buffer,2,Release)(buffer));
    CHECK(VirtualFree(base,0,MEM_RELEASE));
    puts("V07 GUEST STRUCTURED_BUFFER_VIEWS PASS full_size=1 strides=6 srv=6 uav=6");
    rd.Width=16;
    base=VirtualAlloc(NULL,16,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);
    CHECK(base);
    CHECK(METHOD(dev,133,NativeColorPlaceLayout)(dev,(uintptr_t)base,&rd,UINT32_MAX,NULL,&IID_ID3D12Resource,&buffer)==S_OK&&buffer);
    CHECK(METHOD(dev,14,BarrierCreateDescriptors)(dev,&dh,&IID_ID3D12DescriptorHeap,&heap)==S_OK&&heap);
    sh.ptr=METHOD(heap,9,BarrierCpuHandle)(heap);uh.ptr=sh.ptr+32;
    const UINT formats[]={41,42,43,54,56,57,58,59,61,62,63,64};
    const UINT sizes[]={4,4,4,2,2,2,2,2,1,1,1,1};
    const UINT codes[]={22,20,21,13,7,11,8,12,1,5,2,6};
    for(unsigned i=0;i<12;i++){
        UINT n=16/sizes[i];
        D3D12_SHADER_RESOURCE_VIEW_DESC sd={.Format=(DXGI_FORMAT)formats[i],.ViewDimension=D3D12_SRV_DIMENSION_BUFFER,
            .Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,.Buffer={.NumElements=n}};
        D3D12_UNORDERED_ACCESS_VIEW_DESC ud={.Format=sd.Format,.ViewDimension=D3D12_UAV_DIMENSION_BUFFER,.Buffer={.NumElements=n}};
        METHOD(dev,18,NativeColorSrv)(dev,buffer,&sd,sh);METHOD(dev,19,AddressedColorUav)(dev,buffer,NULL,&ud,uh);
        uint64_t addr=(uintptr_t)base;
        uint32_t expected[8]={(uint32_t)addr,(uint32_t)(addr>>32)|(sizes[i]<<16),n,4u|(1u<<9)|(codes[i]<<12)|(1u<<24)};
        CHECK(!memcmp((const void *)sh.ptr,expected,32)&&!memcmp((const void *)uh.ptr,expected,32));
    }
    CHECK(!METHOD(heap,2,Release)(heap));CHECK(!METHOD(buffer,2,Release)(buffer));
    CHECK(VirtualFree(base,0,MEM_RELEASE));
    puts("V07 GUEST TYPED_BUFFER_VIEWS PASS scalar_formats=12 srv=12 uav=12 exact_r32_uint=1");
    return 0;
}
typedef void (WINAPI *DepthCreateDsv)(void *,void *,const D3D12_DEPTH_STENCIL_VIEW_DESC *,D3D12_CPU_DESCRIPTOR_HANDLE);
static int depth_attachment_candidate_control(void *dev){
    const DXGI_FORMAT formats[]={19,39,44,53},typed[]={20,40,45,55},sampled[]={21,41,46,56};
    const UINT texels[]={8,4,4,2};
    D3D12_HEAP_PROPERTIES hp={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
    NativeColorAllocation query=METHOD(dev,25,NativeColorAllocation);
    unsigned cases=0,views=0,placed=0,negative=0;
    for(unsigned f=0;f<4;f++)for(unsigned extent=0;extent<2;extent++)for(unsigned deny=0;deny<2;deny++){
        D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=extent?2560:17,.Height=extent?1440:9,
            .DepthOrArraySize=1,.MipLevels=1,.Format=formats[f],.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN,
            .Flags=(D3D12_RESOURCE_FLAGS)(0x00800002u|(deny?8u:0u))};
        D3D12_RESOURCE_ALLOCATION_INFO info={0},plain={0},bad={0};
        CHECK(query(&info,dev,1,1,&rd)==&info&&info.SizeInBytes>=rd.Width*rd.Height*texels[f]&&
            info.SizeInBytes!=UINT64_MAX&&info.Alignment==65536&&info.SizeInBytes%info.Alignment==0);
        D3D12_RESOURCE_DESC baseline=rd;baseline.Flags=(D3D12_RESOURCE_FLAGS)(2u|(deny?8u:0u));
        CHECK(query(&plain,dev,1,1,&baseline)==&plain&&plain.SizeInBytes==info.SizeInBytes&&plain.Alignment==info.Alignment);
        D3D12_RESOURCE_DESC invalid=rd;invalid.Flags=(D3D12_RESOURCE_FLAGS)((unsigned)rd.Flags|0x40000000u);
        CHECK(query(&bad,dev,1,1,&invalid)==&bad&&bad.SizeInBytes==UINT64_MAX);negative++;
        invalid=rd;invalid.SampleDesc.Count=4;
        CHECK(query(&bad,dev,1,1,&invalid)==&bad&&bad.SizeInBytes==UINT64_MAX);negative++;
        D3D12_CLEAR_VALUE clear={.Format=typed[f],.DepthStencil={1.0f,0}};
        void *image=NULL,*dsv=NULL,*srvheap=NULL;
        CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&rd,D3D12_RESOURCE_STATE_DEPTH_WRITE,&clear,&IID_ID3D12Resource,&image)==S_OK&&image);
        D3D12_DESCRIPTOR_HEAP_DESC dh={.Type=D3D12_DESCRIPTOR_HEAP_TYPE_DSV,.NumDescriptors=1};
        CHECK(METHOD(dev,14,BarrierCreateDescriptors)(dev,&dh,&IID_ID3D12DescriptorHeap,&dsv)==S_OK&&dsv);
        D3D12_CPU_DESCRIPTOR_HANDLE h={.ptr=METHOD(dsv,9,BarrierCpuHandle)(dsv)};
        CHECK(h.ptr);METHOD(dev,21,DepthCreateDsv)(dev,image,NULL,h);views++;
        if(!deny){
            dh.Type=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
            dh.NumDescriptors=(f==0||f==2)?2:1;
            CHECK(METHOD(dev,14,BarrierCreateDescriptors)(dev,&dh,&IID_ID3D12DescriptorHeap,&srvheap)==S_OK&&srvheap);
            h.ptr=METHOD(srvheap,9,BarrierCpuHandle)(srvheap);CHECK(h.ptr);
            D3D12_SHADER_RESOURCE_VIEW_DESC sd={.Format=sampled[f],.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE2D,
                .Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,.Texture2D={.MipLevels=1}};
            METHOD(dev,18,NativeColorSrv)(dev,image,&sd,h);views++;
            if(dh.NumDescriptors==2){h.ptr+=32;sd.Format=(DXGI_FORMAT)(sampled[f]+1);sd.Texture2D.PlaneSlice=1;
                METHOD(dev,18,NativeColorSrv)(dev,image,&sd,h);views++;}
            CHECK(!METHOD(srvheap,2,Release)(srvheap));
        }
        CHECK(!METHOD(dsv,2,Release)(dsv));CHECK(!METHOD(image,2,Release)(image));
        cases++;
        if(!extent&&!deny){
            // Opaque addressed ownership only, no CPU pixel or HTILE mapping.
            void *base=VirtualAlloc(NULL,(SIZE_T)(info.SizeInBytes+info.Alignment),MEM_RESERVE,PAGE_NOACCESS);
            CHECK(base);
            uintptr_t address=((uintptr_t)base+info.Alignment-1)&~(uintptr_t)(info.Alignment-1);
            void *first=NULL,*overlap=NULL;
            CHECK(METHOD(dev,44,CreateAddressed)(dev,address,&rd,D3D12_RESOURCE_STATE_DEPTH_WRITE,&clear,&IID_ID3D12Resource,&first)==S_OK&&first);
            CHECK(FAILED(METHOD(dev,44,CreateAddressed)(dev,address,&rd,D3D12_RESOURCE_STATE_DEPTH_WRITE,&clear,&IID_ID3D12Resource,&overlap))&&!overlap);negative++;
            CHECK(!METHOD(first,2,Release)(first));
            CHECK(METHOD(dev,44,CreateAddressed)(dev,address,&rd,D3D12_RESOURCE_STATE_DEPTH_READ,&clear,&IID_ID3D12Resource,&first)==S_OK&&first);
            CHECK(!METHOD(first,2,Release)(first));CHECK(VirtualFree(base,0,MEM_RELEASE));placed++;
        }
    }
    CHECK(cases==16&&views==28&&placed==4&&negative==36);
    // Exercise the exact addressed shader-read path and every typeless
    // depth family. The title allocation is full size; the other cases
    // use odd extents to ensure that no size is hard-coded.
    for(unsigned f=0;f<4;f++){
        D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=f?17:2560,.Height=f?9:1440,
            .DepthOrArraySize=1,.MipLevels=1,.Format=formats[f],.SampleDesc={1,0},
            .Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN,.Flags=(D3D12_RESOURCE_FLAGS)0x04800002u};
        D3D12_RESOURCE_ALLOCATION_INFO info={0};
        CHECK(query(&info,dev,1,1,&rd)==&info&&info.SizeInBytes!=UINT64_MAX&&info.Alignment==65536);
        void *base=VirtualAlloc(NULL,(SIZE_T)(info.SizeInBytes+info.Alignment),MEM_RESERVE,PAGE_NOACCESS);
        CHECK(base);
        uintptr_t address=((uintptr_t)base+info.Alignment-1)&~(uintptr_t)(info.Alignment-1);
        NativeColorPlaceLayout place=METHOD(dev,133,NativeColorPlaceLayout);
        void *image=NULL,*overlap=NULL,*heap=NULL;
        CHECK(place(dev,address,&rd,6,NULL,&IID_ID3D12Resource,&image)==S_OK&&image);
        CHECK(FAILED(place(dev,address,&rd,6,NULL,&IID_ID3D12Resource,&overlap))&&!overlap);
        D3D12_DESCRIPTOR_HEAP_DESC dh={.Type=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,.NumDescriptors=1};
        CHECK(METHOD(dev,14,BarrierCreateDescriptors)(dev,&dh,&IID_ID3D12DescriptorHeap,&heap)==S_OK&&heap);
        D3D12_CPU_DESCRIPTOR_HANDLE h={.ptr=METHOD(heap,9,BarrierCpuHandle)(heap)};
        D3D12_SHADER_RESOURCE_VIEW_DESC sd={.Format=sampled[f],.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE2D,
            .Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,.Texture2D={.MipLevels=1}};
        CHECK(h.ptr);METHOD(dev,18,NativeColorSrv)(dev,image,&sd,h);
        CHECK(!METHOD(heap,2,Release)(heap));CHECK(!METHOD(image,2,Release)(image));
        D3D12_RESOURCE_DESC unsupported=rd;unsupported.Flags=(D3D12_RESOURCE_FLAGS)0x04800006u;
        CHECK(FAILED(place(dev,address,&unsupported,6,NULL,&IID_ID3D12Resource,&image))&&!image);
        CHECK(FAILED(place(dev,address,&rd,3,NULL,&IID_ID3D12Resource,&image))&&!image);
        CHECK(place(dev,address,&rd,6,NULL,&IID_ID3D12Resource,&image)==S_OK&&image);
        CHECK(!METHOD(image,2,Release)(image));CHECK(VirtualFree(base,0,MEM_RELEASE));
    }
    puts("V07 GUEST PAIRED_DEPTH_MODIFIER PASS families=4 full_size=1 slot133=1 sampled_views=4 negatives=12");
    printf("V07 GUEST DEPTH_ATTACHMENT_CANDIDATE PASS cases=%u views=%u addressed=%u negatives=%u\n",cases,views,placed,negative);
    return 0;
}
#endif
#if defined(WH_ENABLE_INTEGER_ATTACHMENT_CONTROL) && WH_ENABLE_INTEGER_ATTACHMENT_CONTROL == 1
static int integer_attachment_guest_control(void *dev,void *queue){
    D3D12_HEAP_PROPERTIES hp={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
    NativeColorAllocation query=METHOD(dev,25,NativeColorAllocation);
    for(unsigned i=0;i<2;i++){
        D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=640,.Height=1440,
            .DepthOrArraySize=1,.MipLevels=1,.Format=i?DXGI_FORMAT_R32_SINT:DXGI_FORMAT_R32_UINT,
            .SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN,.Flags=(D3D12_RESOURCE_FLAGS)0x00300005u};
        D3D12_RESOURCE_ALLOCATION_INFO info={0},bad={0};
        CHECK(query(&info,dev,1,1,&rd)==&info&&info.SizeInBytes>=3686400&&info.SizeInBytes!=UINT64_MAX&&info.Alignment==65536);
        D3D12_RESOURCE_DESC invalid=rd;invalid.Flags=(D3D12_RESOURCE_FLAGS)0x40300005u;
        CHECK(query(&bad,dev,1,1,&invalid)==&bad&&bad.SizeInBytes==UINT64_MAX);
        void *base=VirtualAlloc(NULL,(SIZE_T)(info.SizeInBytes+info.Alignment),MEM_RESERVE,PAGE_NOACCESS);
        CHECK(base);uintptr_t address=((uintptr_t)base+info.Alignment-1)&~(uintptr_t)(info.Alignment-1);
        void *image=NULL,*overlap=NULL;
        CHECK(METHOD(dev,44,CreateAddressed)(dev,address,&rd,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,&image)==S_OK&&image);
        CHECK(FAILED(METHOD(dev,44,CreateAddressed)(dev,address,&rd,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,&overlap))&&!overlap);
        CHECK(!METHOD(image,2,Release)(image));CHECK(VirtualFree(base,0,MEM_RELEASE));
        rd.Width=8;rd.Height=8;
        CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&rd,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,&image)==S_OK&&image);
        D3D12_DESCRIPTOR_HEAP_DESC dh={.Type=D3D12_DESCRIPTOR_HEAP_TYPE_RTV,.NumDescriptors=1};
        void *heap=NULL,*buf=NULL,*alloc=NULL,*list=NULL;
        CHECK(METHOD(dev,14,BarrierCreateDescriptors)(dev,&dh,&IID_ID3D12DescriptorHeap,&heap)==S_OK&&heap);
        D3D12_CPU_DESCRIPTOR_HANDLE handle={.ptr=METHOD(heap,9,BarrierCpuHandle)(heap)};
        METHOD(dev,20,BarrierCreateRtv)(dev,image,NULL,handle);
        D3D12_HEAP_PROPERTIES rb=hp;rb.Type=D3D12_HEAP_TYPE_READBACK;
        D3D12_RESOURCE_DESC bd={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=2048,.Height=1,.DepthOrArraySize=1,.MipLevels=1,
            .SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
        CHECK(METHOD(dev,27,CreateRes)(dev,&rb,0,&bd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&buf)==S_OK);
        UINT ld[4]={D3D12_COMMAND_LIST_TYPE_DIRECT,0,1,0};
        CHECK(METHOD(dev,9,CreateAlloc)(dev,D3D12_COMMAND_LIST_TYPE_DIRECT,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
        CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
        FLOAT v=i?-7.0f:7.0f;const FLOAT color[]={v,v,v,v};
        METHOD(list,52,BarrierClearRtv)(list,handle,color,0,NULL);
        D3D12_RESOURCE_BARRIER barrier={.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION};
        barrier.Transition.pResource=image;barrier.Transition.Subresource=UINT32_MAX;
        barrier.Transition.StateBefore=D3D12_RESOURCE_STATE_RENDER_TARGET;barrier.Transition.StateAfter=D3D12_RESOURCE_STATE_COPY_SOURCE;
        METHOD(list,26,BarrierLegacy)(list,1,&barrier);
        D3D12_TEXTURE_COPY_LOCATION src={.pResource=image,.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,.SubresourceIndex=0};
        D3D12_TEXTURE_COPY_LOCATION dst={.pResource=buf,.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint={.Offset=0,.Footprint={.Format=rd.Format,.Width=8,.Height=8,.Depth=1,.RowPitch=256}}};
        METHOD(list,16,BarrierCopyTexture)(list,&dst,0,0,0,&src,NULL);
        CHECK(METHOD(list,9,NoArg)(list)==S_OK);METHOD(queue,10,Execute)(queue,1,&list);
        void *mapped=NULL;D3D12_RANGE read={0,2048},written={0,0};
        CHECK(METHOD(buf,8,Map)(buf,0,&read,&mapped)==S_OK&&mapped);
        for(unsigned y=0;y<8;y++)for(unsigned x=0;x<8;x++){
            int32_t value;memcpy(&value,(unsigned char*)mapped+y*256+x*4,4);CHECK(value==(i?-7:7));
        }
        METHOD(buf,9,Unmap)(buf,0,&written);
        CHECK(!METHOD(list,2,Release)(list));CHECK(!METHOD(alloc,2,Release)(alloc));
        CHECK(!METHOD(buf,2,Release)(buf));CHECK(!METHOD(heap,2,Release)(heap));CHECK(!METHOD(image,2,Release)(image));
    }
    puts("V07 GUEST INTEGER_ATTACHMENT PASS formats=2 addressed=2 pixels=128 negatives=4");
    return 0;
}
#endif
#if defined(WH_ENABLE_FLOAT_ATTACHMENT_CONTROL) && WH_ENABLE_FLOAT_ATTACHMENT_CONTROL == 1
static int aligned_mip_guest_control(void *dev,void *queue){
    D3D12_HEAP_PROPERTIES hp={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
    NativeColorAllocation query=METHOD(dev,25,NativeColorAllocation);
    D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=160,.Height=90,
        .DepthOrArraySize=1,.MipLevels=5,.Format=DXGI_FORMAT_R16_FLOAT,.SampleDesc={1,0},
        .Layout=(D3D12_TEXTURE_LAYOUT)258,.Flags=(D3D12_RESOURCE_FLAGS)0x00300004u};
    D3D12_RESOURCE_ALLOCATION_INFO plain={0},info={0},bad={0};
    CHECK(query(&plain,dev,1,1,&rd)==&plain&&plain.SizeInBytes==41984&&plain.Alignment==256);
    rd.Alignment=4096;
    CHECK(query(&info,dev,1,1,&rd)==&info&&info.SizeInBytes==45056&&info.Alignment==4096);
    D3D12_RESOURCE_DESC invalid=rd;invalid.Alignment=8192;
    CHECK(query(&bad,dev,1,1,&invalid)==&bad&&bad.SizeInBytes==UINT64_MAX);
    invalid=rd;invalid.Width=1024;
    CHECK(query(&bad,dev,1,1,&invalid)==&bad&&bad.SizeInBytes==UINT64_MAX);
    unsigned char *base=VirtualAlloc(NULL,(SIZE_T)info.SizeInBytes,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);
    CHECK(base);memset(base,0xa7,(SIZE_T)info.SizeInBytes);
    void *src=NULL,*dst=NULL,*overlap=NULL;
    CHECK(FAILED(METHOD(dev,44,CreateAddressed)(dev,(uintptr_t)base+256,&rd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&overlap))&&!overlap);
    CHECK(METHOD(dev,44,CreateAddressed)(dev,(uintptr_t)base,&rd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&dst)==S_OK&&dst);
    CHECK(FAILED(METHOD(dev,44,CreateAddressed)(dev,(uintptr_t)base,&rd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&overlap))&&!overlap);
    CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&rd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&src)==S_OK&&src);
    D3D12_RESOURCE_DESC bd={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=5*65536,.Height=1,.DepthOrArraySize=1,.MipLevels=1,
        .SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    void *upload=NULL,*readback=NULL,*alloc=NULL,*list=NULL;
    hp.Type=D3D12_HEAP_TYPE_UPLOAD;
    CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&bd,D3D12_RESOURCE_STATE_GENERIC_READ,NULL,&IID_ID3D12Resource,&upload)==S_OK);
    hp.Type=D3D12_HEAP_TYPE_READBACK;
    CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&bd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&readback)==S_OK);
    D3D12_RANGE empty={0,0},all={0,5*65536};
    void *mapped=NULL;CHECK(METHOD(upload,8,Map)(upload,0,&empty,&mapped)==S_OK&&mapped);
    for(UINT m=0;m<5;m++)memset((unsigned char*)mapped+m*65536,(int)(m+17),65536);
    METHOD(upload,9,Unmap)(upload,0,&all);
    CHECK(METHOD(dev,9,CreateAlloc)(dev,D3D12_COMMAND_LIST_TYPE_DIRECT,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
    UINT ld[4]={D3D12_COMMAND_LIST_TYPE_DIRECT,0,1,0};
    CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
    for(UINT m=0;m<5;m++){
        D3D12_TEXTURE_COPY_LOCATION a={.pResource=upload,.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint={.Offset=m*65536,.Footprint={.Format=rd.Format,.Width=160>>m,.Height=90>>m,.Depth=1,.RowPitch=512}}};
        D3D12_TEXTURE_COPY_LOCATION b={.pResource=src,.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,.SubresourceIndex=m};
        METHOD(list,16,BarrierCopyTexture)(list,&b,0,0,0,&a,NULL);
    }
    D3D12_RESOURCE_BARRIER tr={.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION};
    tr.Transition.Subresource=UINT32_MAX;tr.Transition.StateBefore=D3D12_RESOURCE_STATE_COPY_DEST;tr.Transition.StateAfter=D3D12_RESOURCE_STATE_COPY_SOURCE;
    tr.Transition.pResource=src;METHOD(list,26,BarrierLegacy)(list,1,&tr);
    for(UINT m=0;m<5;m++){
        D3D12_TEXTURE_COPY_LOCATION a={.pResource=src,.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,.SubresourceIndex=m};
        D3D12_TEXTURE_COPY_LOCATION b={.pResource=dst,.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,.SubresourceIndex=m};
        METHOD(list,16,BarrierCopyTexture)(list,&b,0,0,0,&a,NULL);
    }
    tr.Transition.pResource=dst;METHOD(list,26,BarrierLegacy)(list,1,&tr);
    for(UINT m=0;m<5;m++){
        D3D12_TEXTURE_COPY_LOCATION a={.pResource=dst,.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,.SubresourceIndex=m};
        D3D12_TEXTURE_COPY_LOCATION b={.pResource=readback,.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint={.Offset=m*65536,.Footprint={.Format=rd.Format,.Width=160>>m,.Height=90>>m,.Depth=1,.RowPitch=512}}};
        METHOD(list,16,BarrierCopyTexture)(list,&b,0,0,0,&a,NULL);
    }
    CHECK(METHOD(list,9,NoArg)(list)==S_OK);METHOD(queue,10,Execute)(queue,1,&list);
    CHECK(METHOD(readback,8,Map)(readback,0,&all,&mapped)==S_OK&&mapped);
    for(UINT m=0;m<5;m++)for(UINT y=0;y<(90u>>m);y++)for(UINT x=0;x<(160u>>m)*2;x++)
        CHECK(((unsigned char*)mapped)[m*65536+y*512+x]==m+17);
    METHOD(readback,9,Unmap)(readback,0,&empty);
    CHECK(!METHOD(list,2,Release)(list));CHECK(!METHOD(alloc,2,Release)(alloc));
    CHECK(!METHOD(src,2,Release)(src));CHECK(!METHOD(dst,2,Release)(dst));
    CHECK(!METHOD(upload,2,Release)(upload));CHECK(!METHOD(readback,2,Release)(readback));
    for(size_t at=(size_t)plain.SizeInBytes;at<(size_t)info.SizeInBytes;at++)CHECK(base[at]==0xa7);
    CHECK(VirtualFree(base,0,MEM_RELEASE));
    puts("V07 GUEST ALIGNED_MIP PASS mips=5 payload=41984 reservation=45056 padding=preserved negatives=4");
    return 0;
}
/* Exact single-mip RG32_FLOAT UAV, plus representative 1/2/16-byte
 * formats. Exercise the normal guest creation/descriptor/copy ABI,
 * not only a native image construction control. */
static int single_mip_projection_control(void *dev,void *queue){
    const DXGI_FORMAT formats[]={DXGI_FORMAT_R8_UNORM,DXGI_FORMAT_R16_FLOAT,DXGI_FORMAT_R32G32_FLOAT,DXGI_FORMAT_R32G32B32A32_FLOAT};
    const UINT texels[]={1,2,8,16};
    D3D12_HEAP_PROPERTIES hp={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
    unsigned cases=0,pixels=0;
    for(UINT f=0;f<4;f++){
        UINT w=f==2?160:17,h=f==2?90:9,pitch=(w*texels[f]+255)&~255u;
        D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=w,.Height=h,
            .DepthOrArraySize=1,.MipLevels=1,.Format=formats[f],.SampleDesc={1,0},
            .Layout=(D3D12_TEXTURE_LAYOUT)258,.Flags=(D3D12_RESOURCE_FLAGS)0x00300004u};
        D3D12_RESOURCE_ALLOCATION_INFO info={0};
        CHECK(METHOD(dev,25,NativeColorAllocation)(&info,dev,1,1,&rd)==&info);
        CHECK(info.SizeInBytes!=UINT64_MAX&&info.SizeInBytes>=w*h*texels[f]&&info.Alignment==256);
        if(f==2)CHECK(info.SizeInBytes==117760);
        unsigned char *base=VirtualAlloc(NULL,(SIZE_T)info.SizeInBytes+512,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);
        CHECK(base);memset(base,0xa7,(SIZE_T)info.SizeInBytes+512);
        void *image=NULL,*overlap=NULL,*heap=NULL;
        CHECK(METHOD(dev,133,NativeColorPlaceLayout)(dev,(uintptr_t)base+256,&rd,3,NULL,&IID_ID3D12Resource,&image)==S_OK&&image);
        CHECK(FAILED(METHOD(dev,133,NativeColorPlaceLayout)(dev,(uintptr_t)base+256,&rd,3,NULL,&IID_ID3D12Resource,&overlap))&&!overlap);
        D3D12_DESCRIPTOR_HEAP_DESC dh={.Type=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,.NumDescriptors=2};
        CHECK(METHOD(dev,14,BarrierCreateDescriptors)(dev,&dh,&IID_ID3D12DescriptorHeap,&heap)==S_OK&&heap);
        D3D12_CPU_DESCRIPTOR_HANDLE sh={.ptr=METHOD(heap,9,BarrierCpuHandle)(heap)},uh={.ptr=sh.ptr+32};
        D3D12_SHADER_RESOURCE_VIEW_DESC sd={.Format=rd.Format,.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE2D,
            .Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,.Texture2D={.MipLevels=1}};
        D3D12_UNORDERED_ACCESS_VIEW_DESC ud={.Format=rd.Format,.ViewDimension=D3D12_UAV_DIMENSION_TEXTURE2D};
        CHECK(sh.ptr);METHOD(dev,18,NativeColorSrv)(dev,image,&sd,sh);METHOD(dev,19,AddressedColorUav)(dev,image,NULL,&ud,uh);
        CHECK(!METHOD(heap,2,Release)(heap));CHECK(!METHOD(image,2,Release)(image));
        CHECK(METHOD(dev,44,CreateAddressed)(dev,(uintptr_t)base+256,&rd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&image)==S_OK&&image);
        D3D12_RESOURCE_DESC bd={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=(uint64_t)pitch*h,.Height=1,.DepthOrArraySize=1,
            .MipLevels=1,.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
        void *upload=NULL,*readback=NULL,*alloc=NULL,*list=NULL;
        hp.Type=D3D12_HEAP_TYPE_UPLOAD;
        CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&bd,D3D12_RESOURCE_STATE_GENERIC_READ,NULL,&IID_ID3D12Resource,&upload)==S_OK);
        hp.Type=D3D12_HEAP_TYPE_READBACK;
        CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&bd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&readback)==S_OK);
        D3D12_RANGE empty={0,0},all={0,(SIZE_T)bd.Width};void *mapped=NULL;
        CHECK(METHOD(upload,8,Map)(upload,0,&empty,&mapped)==S_OK&&mapped);
        for(UINT y=0;y<h;y++)for(UINT i=0;i<pitch;i++)
            ((unsigned char*)mapped)[y*pitch+i]=(unsigned char)((i+13*y+7*f)%127);
        METHOD(upload,9,Unmap)(upload,0,&all);
        CHECK(METHOD(dev,9,CreateAlloc)(dev,D3D12_COMMAND_LIST_TYPE_DIRECT,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
        UINT ld[4]={D3D12_COMMAND_LIST_TYPE_DIRECT,0,1,0};
        CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
        D3D12_TEXTURE_COPY_LOCATION a={.pResource=upload,.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint={.Offset=0,.Footprint={.Format=rd.Format,.Width=w,.Height=h,.Depth=1,.RowPitch=pitch}}};
        D3D12_TEXTURE_COPY_LOCATION b={.pResource=image,.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,.SubresourceIndex=0};
        METHOD(list,16,BarrierCopyTexture)(list,&b,0,0,0,&a,NULL);
        D3D12_RESOURCE_BARRIER tr={.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION};
        tr.Transition.pResource=image;tr.Transition.Subresource=UINT32_MAX;
        tr.Transition.StateBefore=D3D12_RESOURCE_STATE_COPY_DEST;tr.Transition.StateAfter=D3D12_RESOURCE_STATE_COPY_SOURCE;
        METHOD(list,26,BarrierLegacy)(list,1,&tr);
        a.pResource=readback;METHOD(list,16,BarrierCopyTexture)(list,&a,0,0,0,&b,NULL);
        CHECK(METHOD(list,9,NoArg)(list)==S_OK);METHOD(queue,10,Execute)(queue,1,&list);
        CHECK(METHOD(readback,8,Map)(readback,0,&all,&mapped)==S_OK&&mapped);
        for(UINT y=0;y<h;y++)for(UINT i=0;i<w*texels[f];i++)
            CHECK(((unsigned char*)mapped)[y*pitch+i]==(unsigned char)((i+13*y+7*f)%127));
        METHOD(readback,9,Unmap)(readback,0,&empty);
        CHECK(!METHOD(list,2,Release)(list));CHECK(!METHOD(alloc,2,Release)(alloc));
        CHECK(!METHOD(upload,2,Release)(upload));CHECK(!METHOD(readback,2,Release)(readback));
        CHECK(!METHOD(image,2,Release)(image));
        for(UINT i=0;i<256;i++)CHECK(base[i]==0xa7&&base[256+info.SizeInBytes+i]==0xa7);
        CHECK(VirtualFree(base,0,MEM_RELEASE));cases++;pixels+=w*h;hp.Type=D3D12_HEAP_TYPE_DEFAULT;
    }
    printf("V07 GUEST SINGLE_MIP_PROJECTION PASS cases=%u exact_rg32=1 bytes=117760 alignment=256 views=8 pixels=%u overlap=4 guards=preserved\n",cases,pixels);
    const UINT aligned_formats[]={41,42,62},sizes[]={61440,61440,16384};
    for(unsigned f=0;f<3;f++){
        D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Alignment=4096,.Width=160,.Height=90,
            .DepthOrArraySize=1,.MipLevels=1,.Format=(DXGI_FORMAT)aligned_formats[f],.SampleDesc={1,0},
            .Layout=(D3D12_TEXTURE_LAYOUT)258,.Flags=(D3D12_RESOURCE_FLAGS)0x00300004u};
        D3D12_RESOURCE_ALLOCATION_INFO info={0};
        CHECK(METHOD(dev,25,NativeColorAllocation)(&info,dev,1,1,&rd)==&info&&info.SizeInBytes==sizes[f]&&info.Alignment==4096);
        unsigned char *base=VirtualAlloc(NULL,(SIZE_T)info.SizeInBytes,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);
        CHECK(base);void *image=NULL;
        CHECK(FAILED(METHOD(dev,133,NativeColorPlaceLayout)(dev,(uintptr_t)base+256,&rd,3,NULL,&IID_ID3D12Resource,&image))&&!image);
        CHECK(METHOD(dev,133,NativeColorPlaceLayout)(dev,(uintptr_t)base,&rd,3,NULL,&IID_ID3D12Resource,&image)==S_OK&&image);
        CHECK(!METHOD(image,2,Release)(image));CHECK(VirtualFree(base,0,MEM_RELEASE));
        rd.Width=16384;
        CHECK(METHOD(dev,25,NativeColorAllocation)(&info,dev,1,1,&rd)==&info&&info.SizeInBytes==UINT64_MAX);
    }
    puts("V07 GUEST SINGLE_MIP_ALIGNMENT PASS formats=3 alignment=4096 negatives=6");
    return 0;
}
static int float_attachment_guest_control(void *dev,void *queue){
    const DXGI_FORMAT formats[]={
#define WH_FORMAT(dxgi,vk,bytes,gfx,channels,execution,xg,general,clear,storage) (DXGI_FORMAT)((general&&dxgi!=67)?dxgi:0),
#include "../../../guest/retail-formats.def"
#undef WH_FORMAT
    };
    D3D12_HEAP_PROPERTIES hp={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
    NativeColorAllocation query=METHOD(dev,25,NativeColorAllocation);
    unsigned supported=0,unsupported=0,negative=0,exact=0,exact_rg=0,exact_uint=0,packed10=0,packed11=0,bgra=0;
    for(unsigned usage=0;usage<2;usage++)for(unsigned f=0;f<sizeof(formats)/sizeof(formats[0]);f++){
        if(!formats[f])continue;
        D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=17,.Height=9,
            .DepthOrArraySize=1,.MipLevels=1,.Format=formats[f],.SampleDesc={1,0},
            .Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN,.Flags=D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
        if(formats[f]==DXGI_FORMAT_R32_FLOAT||formats[f]==DXGI_FORMAT_R10G10B10A2_UNORM||formats[f]==DXGI_FORMAT_R11G11B10_FLOAT||(usage&&(formats[f]==DXGI_FORMAT_R32G32_FLOAT||formats[f]==DXGI_FORMAT_R32G32_UINT))){rd.Width=2560;rd.Height=1440;}
        if(formats[f]==DXGI_FORMAT_B8G8R8A8_UNORM){rd.Width=994;rd.Height=624;}
        rd.Flags=(D3D12_RESOURCE_FLAGS)(1u|(usage?4u:0u));
        D3D12_RESOURCE_ALLOCATION_INFO plain={0},info={0},bad={0};
        CHECK(query(&plain,dev,1,1,&rd)==&plain);
        rd.Flags=(D3D12_RESOURCE_FLAGS)(0x00c00001u|(usage?4u:0u));
        CHECK(query(&info,dev,1,1,&rd)==&info);
        if(plain.SizeInBytes==UINT64_MAX){
            CHECK(formats[f]!=DXGI_FORMAT_R32_FLOAT&&formats[f]!=DXGI_FORMAT_R10G10B10A2_UNORM&&formats[f]!=DXGI_FORMAT_B8G8R8A8_UNORM&&!(usage&&(formats[f]==DXGI_FORMAT_R32G32_FLOAT||formats[f]==DXGI_FORMAT_R32G32_UINT))&&info.SizeInBytes==UINT64_MAX);
            unsupported++;continue;
        }
        CHECK(info.SizeInBytes==plain.SizeInBytes&&info.Alignment==plain.Alignment&&info.Alignment==65536);
        D3D12_RESOURCE_DESC invalid=rd;invalid.Flags=(D3D12_RESOURCE_FLAGS)0x40c00001u;
        CHECK(query(&bad,dev,1,1,&invalid)==&bad&&bad.SizeInBytes==UINT64_MAX);negative++;
        invalid=rd;invalid.Flags=(D3D12_RESOURCE_FLAGS)0x00c00009u;
        CHECK(query(&bad,dev,1,1,&invalid)==&bad&&bad.SizeInBytes==UINT64_MAX);negative++;
        void *base=VirtualAlloc(NULL,(SIZE_T)(info.SizeInBytes+info.Alignment),MEM_RESERVE,PAGE_NOACCESS);
        CHECK(base);uintptr_t address=((uintptr_t)base+info.Alignment-1)&~(uintptr_t)(info.Alignment-1);
        void *image=NULL,*overlap=NULL;
        CHECK(METHOD(dev,44,CreateAddressed)(dev,address,&rd,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,&image)==S_OK&&image);
        CHECK(FAILED(METHOD(dev,44,CreateAddressed)(dev,address,&rd,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,&overlap))&&!overlap);negative++;
        CHECK(!METHOD(image,2,Release)(image));
        if(formats[f]==DXGI_FORMAT_R10G10B10A2_UNORM||formats[f]==DXGI_FORMAT_B8G8R8A8_UNORM){
            CHECK(METHOD(dev,133,NativeColorPlaceLayout)(dev,address,&rd,usage?3:6,NULL,&IID_ID3D12Resource,&image)==S_OK&&image);
            CHECK(!METHOD(image,2,Release)(image));
        }
        CHECK(VirtualFree(base,0,MEM_RELEASE));
        CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&rd,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,&image)==S_OK&&image);
        D3D12_DESCRIPTOR_HEAP_DESC dh={.Type=D3D12_DESCRIPTOR_HEAP_TYPE_RTV,.NumDescriptors=1};
        void *heap=NULL;
        CHECK(METHOD(dev,14,BarrierCreateDescriptors)(dev,&dh,&IID_ID3D12DescriptorHeap,&heap)==S_OK&&heap);
        D3D12_CPU_DESCRIPTOR_HANDLE handle={.ptr=METHOD(heap,9,BarrierCpuHandle)(heap)};
        METHOD(dev,20,BarrierCreateRtv)(dev,image,NULL,handle);
        CHECK(!METHOD(heap,2,Release)(heap));
        if(usage){
            dh.Type=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
            CHECK(METHOD(dev,14,BarrierCreateDescriptors)(dev,&dh,&IID_ID3D12DescriptorHeap,&heap)==S_OK&&heap);
            handle.ptr=METHOD(heap,9,BarrierCpuHandle)(heap);
            D3D12_UNORDERED_ACCESS_VIEW_DESC view={.Format=rd.Format,.ViewDimension=D3D12_UAV_DIMENSION_TEXTURE2D};
            METHOD(dev,19,AddressedColorUav)(dev,image,NULL,&view,handle);
            CHECK(!METHOD(heap,2,Release)(heap));dh.Type=D3D12_DESCRIPTOR_HEAP_TYPE_RTV;
            if(formats[f]==DXGI_FORMAT_R32G32_FLOAT)exact_rg=1;
            if(formats[f]==DXGI_FORMAT_R32G32_UINT)exact_uint=1;
        }
        CHECK(!METHOD(image,2,Release)(image));
        supported++;
        if(formats[f]==DXGI_FORMAT_R32_FLOAT||formats[f]==DXGI_FORMAT_R10G10B10A2_UNORM||formats[f]==DXGI_FORMAT_R11G11B10_FLOAT||formats[f]==DXGI_FORMAT_B8G8R8A8_UNORM){
            const int bgra8=formats[f]==DXGI_FORMAT_B8G8R8A8_UNORM;
            const int r32=formats[f]==DXGI_FORMAT_R32_FLOAT;
            const int rgb10=formats[f]==DXGI_FORMAT_R10G10B10A2_UNORM;
            rd.Width=8;rd.Height=8;
            CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&rd,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,&image)==S_OK&&image);
            CHECK(METHOD(dev,14,BarrierCreateDescriptors)(dev,&dh,&IID_ID3D12DescriptorHeap,&heap)==S_OK&&heap);
            handle.ptr=METHOD(heap,9,BarrierCpuHandle)(heap);METHOD(dev,20,BarrierCreateRtv)(dev,image,NULL,handle);
            D3D12_HEAP_PROPERTIES rb=hp;rb.Type=D3D12_HEAP_TYPE_READBACK;
            D3D12_RESOURCE_DESC bd={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=2048,.Height=1,.DepthOrArraySize=1,.MipLevels=1,.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
            void *buf=NULL,*alloc=NULL,*list=NULL;
            CHECK(METHOD(dev,27,CreateRes)(dev,&rb,0,&bd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&buf)==S_OK);
            UINT ld[4]={D3D12_COMMAND_LIST_TYPE_DIRECT,0,1,0};
            CHECK(METHOD(dev,9,CreateAlloc)(dev,D3D12_COMMAND_LIST_TYPE_DIRECT,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
            CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
            const FLOAT color[]={bgra8?1.0f:(r32?0.375f:0.0f),(r32||bgra8)?0.0f:1.0f,0,1};METHOD(list,52,BarrierClearRtv)(list,handle,color,0,NULL);
            D3D12_RESOURCE_BARRIER barrier={.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION};
            barrier.Transition.pResource=image;barrier.Transition.Subresource=UINT32_MAX;
            barrier.Transition.StateBefore=D3D12_RESOURCE_STATE_RENDER_TARGET;barrier.Transition.StateAfter=D3D12_RESOURCE_STATE_COPY_SOURCE;
            METHOD(list,26,BarrierLegacy)(list,1,&barrier);
            D3D12_TEXTURE_COPY_LOCATION src={.pResource=image,.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,.SubresourceIndex=0};
            D3D12_TEXTURE_COPY_LOCATION dst={.pResource=buf,.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                .PlacedFootprint={.Offset=0,.Footprint={.Format=rd.Format,.Width=8,.Height=8,.Depth=1,.RowPitch=256}}};
            METHOD(list,16,BarrierCopyTexture)(list,&dst,0,0,0,&src,NULL);
            CHECK(METHOD(list,9,NoArg)(list)==S_OK);METHOD(queue,10,Execute)(queue,1,&list);
            void *mapped=NULL;D3D12_RANGE read={0,2048},written={0,0};
            CHECK(METHOD(buf,8,Map)(buf,0,&read,&mapped)==S_OK&&mapped);
            for(unsigned y=0;y<8;y++)for(unsigned x=0;x<8;x++){
                uint32_t bits;memcpy(&bits,(unsigned char*)mapped+y*256+x*4,4);
                if(r32){FLOAT value;memcpy(&value,&bits,4);CHECK(value==0.375f);}
                else if(bgra8)CHECK(bits==UINT32_C(0xffff0000));
                else CHECK(bits==(rgb10?UINT32_C(0xc00ffc00):UINT32_C(0x001e0000)));
            }
            METHOD(buf,9,Unmap)(buf,0,&written);
            CHECK(!METHOD(list,2,Release)(list));CHECK(!METHOD(alloc,2,Release)(alloc));
            CHECK(!METHOD(buf,2,Release)(buf));CHECK(!METHOD(heap,2,Release)(heap));CHECK(!METHOD(image,2,Release)(image));
            if(r32)exact++;else if(rgb10)packed10++;else if(bgra8)bgra++;else packed11++;
        }
    }
    CHECK(exact==2&&exact_rg&&exact_uint&&packed10==2&&packed11<=2&&bgra==2&&supported+unsupported==84&&negative==supported*3);
    puts("V07 GUEST BGRA_ATTACHMENT PASS exact_bgra8=2 odd_extent=1 slot133=2 pixels=128");
    printf("V07 GUEST PACKED_COLOR PASS rgb10a2=%u r11g11b10=%u full_size=1 slot133=2 pixels=%u\n",packed10,packed11,64*(packed10+packed11));
    printf("V07 GUEST OPAQUE_ATTACHMENT_MATRIX PASS supported=%u unsupported=%u negatives=%u exact_r32=2 exact_rg32=1 exact_rg32_uint=1 pixels=128\n",supported,unsupported,negative);
    return 0;
}
#endif
static int microtile_execution_control(Factory create){
    HMODULE xm=LoadLibraryW(L"xmem.dll");CHECK(xm);
    uint32_t params[18]={[0]=0x20004,[2]=0x100000,[9]=1,[10]=1,[15]=0x20};
    void *dev=NULL,*queue=NULL;CHECK(create(NULL,params,&device11,&dev)==S_OK&&dev);
    D3D12_COMMAND_QUEUE_DESC qd={.Type=D3D12_COMMAND_LIST_TYPE_DIRECT};
    CHECK(METHOD(dev,8,CreateQueue)(dev,&qd,&IID_ID3D12CommandQueue,&queue)==S_OK&&queue);
    const UINT widths[]={9,1280,9,1280},heights[]={9,720,9,720};
    for(unsigned i=0;i<4;i++){
        const int hdr=i>=2;
        UINT w=widths[i],h=heights[i],pitch=(w*4+255)&~255u,bytes=pitch*h;
        SIZE_T size=(SIZE_T)((w+7)/8)*((h+7)/8)*256;
        D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=w,.Height=h,
            .DepthOrArraySize=1,.MipLevels=1,.Format=hdr?DXGI_FORMAT_R9G9B9E5_SHAREDEXP:DXGI_FORMAT_R32_UINT,.SampleDesc={1,0},
            .Layout=(D3D12_TEXTURE_LAYOUT)258,.Flags=(D3D12_RESOURCE_FLAGS)(hdr?0x00300000u:0x00300004u)};
        unsigned char *src_alloc=VirtualAlloc(NULL,size+512,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);
        unsigned char *dst_alloc=VirtualAlloc(NULL,size+512,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);
        CHECK(src_alloc&&dst_alloc);
        unsigned char *src=src_alloc+(hdr?256:0),*dst=dst_alloc+(hdr?256:0);
        if(hdr){memset(dst_alloc,0x6d,256);memset(dst+size,0x7e,256);}
        memset(src,0x51,size);memset(dst,0xa7,size);
        for(UINT y=0;y<h;y++)for(UINT x=0;x<w;x++){
            SIZE_T a=((SIZE_T)(y/8)*((w+7)/8)+x/8)*256+((x&3)<<2)+((x&4)<<4)+((y&3)<<4)+((y&4)<<5);
            uint32_t value=0x9a810000u^(y*w+x);memcpy(src+a,&value,4);
        }
        void *from=NULL,*to=NULL,*bad=NULL,*buf=NULL,*alloc=NULL,*list=NULL;
        NativeColorPlaceLayout place=METHOD(dev,133,NativeColorPlaceLayout);
        /* Slot 44 accepts legacy state bits; both signatures use UINT at arg 4. */
        NativeColorPlaceLayout state=METHOD(dev,44,NativeColorPlaceLayout);
        CHECK(FAILED(place(dev,(uintptr_t)src+1,&rd,6,NULL,&IID_ID3D12Resource,&bad))&&!bad);
        CHECK(state(dev,(uintptr_t)src,&rd,D3D12_RESOURCE_STATE_COPY_SOURCE,NULL,&IID_ID3D12Resource,&from)==S_OK&&from);
        CHECK(FAILED(place(dev,(uintptr_t)src,&rd,hdr?6:3,NULL,&IID_ID3D12Resource,&bad))&&!bad);
        if(hdr)CHECK(FAILED(place(dev,(uintptr_t)dst,&rd,3,NULL,&IID_ID3D12Resource,&bad))&&!bad);
        CHECK(state(dev,(uintptr_t)dst,&rd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&to)==S_OK&&to);
        D3D12_HEAP_PROPERTIES hp={.Type=D3D12_HEAP_TYPE_READBACK,.CreationNodeMask=1,.VisibleNodeMask=1};
        D3D12_RESOURCE_DESC bd={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=bytes,.Height=1,.DepthOrArraySize=1,.MipLevels=1,
            .SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
        CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&bd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&buf)==S_OK&&buf);
        UINT ld[4]={D3D12_COMMAND_LIST_TYPE_DIRECT,0,1,0};
        CHECK(METHOD(dev,9,CreateAlloc)(dev,D3D12_COMMAND_LIST_TYPE_DIRECT,&IID_ID3D12CommandAllocator,&alloc)==S_OK);
        CHECK(METHOD(dev,73,CreateList)(dev,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,&list)==S_OK);
        D3D12_TEXTURE_COPY_LOCATION a={.pResource=from,.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,.SubresourceIndex=0};
        D3D12_TEXTURE_COPY_LOCATION b={.pResource=to,.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,.SubresourceIndex=0};
        D3D12_TEXTURE_COPY_LOCATION c={.pResource=buf,.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint={.Offset=0,.Footprint={.Format=rd.Format,.Width=w,.Height=h,.Depth=1,.RowPitch=pitch}}};
        METHOD(list,16,BarrierCopyTexture)(list,&b,0,0,0,&a,NULL);
        METHOD(list,16,BarrierCopyTexture)(list,&c,0,0,0,&a,NULL);
        CHECK(METHOD(list,9,NoArg)(list)==S_OK);
        METHOD(queue,10,Execute)(queue,1,&list);
        void *mapped=NULL;D3D12_RANGE read={0,bytes},written={0,0};
        CHECK(METHOD(buf,8,Map)(buf,0,&read,&mapped)==S_OK&&mapped);
        unsigned char *expected=malloc(size);CHECK(expected);memset(expected,0xa7,size);
        for(UINT y=0;y<h;y++)for(UINT x=0;x<w;x++){
            SIZE_T off=((SIZE_T)(y/8)*((w+7)/8)+x/8)*256+((x&3)<<2)+((x&4)<<4)+((y&3)<<4)+((y&4)<<5);
            uint32_t value=0x9a810000u^(y*w+x);
            CHECK(!memcmp((unsigned char*)mapped+(SIZE_T)y*pitch+x*4,&value,4));
            memcpy(expected+off,&value,4);
        }
        CHECK(!memcmp(dst,expected,size));free(expected);
        METHOD(buf,9,Unmap)(buf,0,&written);
        CHECK(!METHOD(list,2,Release)(list));CHECK(!METHOD(alloc,2,Release)(alloc));
        CHECK(!METHOD(buf,2,Release)(buf));CHECK(!METHOD(to,2,Release)(to));CHECK(!METHOD(from,2,Release)(from));
        CHECK(place(dev,(uintptr_t)src,&rd,hdr?6:3,NULL,&IID_ID3D12Resource,&from)==S_OK&&from);
        CHECK(!METHOD(from,2,Release)(from));
        if(hdr)for(unsigned b=0;b<256;b++){CHECK(dst_alloc[b]==0x6d&&dst[size+b]==0x7e);}
        CHECK(VirtualFree(src_alloc,0,MEM_RELEASE)&&VirtualFree(dst_alloc,0,MEM_RELEASE));
        printf(hdr?"V07 GUEST HDR MICROTILE COPY PASS width=%u height=%u bytes=%llu pixels=%u\n":"V07 GUEST MICROTILE PASS width=%u height=%u bytes=%llu pixels=%u\n",w,h,(unsigned long long)size,w*h);
    }
#if defined(WH_ENABLE_OPAQUE_DEPTH_HINT) && WH_ENABLE_OPAQUE_DEPTH_HINT == 1
    CHECK(depth_attachment_candidate_control(dev)==0);
    CHECK(structured_buffer_view_control(dev)==0);
    {
        const unsigned formats[]={19,39,44,53};
        NativeColorAllocation query=METHOD(dev,25,NativeColorAllocation);
        unsigned rows=0;
        for(unsigned f=0;f<4;f++){
            D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=2560,.Height=1440,
                .DepthOrArraySize=1,.MipLevels=1,.Format=(DXGI_FORMAT)formats[f],.SampleDesc={1,0},
                .Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN,.Flags=D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL};
            D3D12_RESOURCE_ALLOCATION_INFO plain={0},info={0};
            CHECK(query(&plain,dev,1,1,&rd)==&plain&&plain.SizeInBytes!=UINT64_MAX&&plain.Alignment==65536);
            for(unsigned k=0;k<16;k++)for(unsigned low=2;low<=6;low+=4){
                rd.Flags=(D3D12_RESOURCE_FLAGS)(low|(k&1?0x00300000u:0)|(k&2?0x00800000u:0)|(k&4?0x04000000u:0)|(k&8?0x80000000u:0));
                D3D12_RESOURCE_DESC saved=rd;
                CHECK(query(&info,dev,1,1,&rd)==&info&&info.SizeInBytes==plain.SizeInBytes&&info.Alignment==plain.Alignment);
                CHECK(!memcmp(&saved,&rd,sizeof(rd)));rows++;
            }
        }
        D3D12_RESOURCE_DESC exact={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=2560,.Height=1440,
            .DepthOrArraySize=1,.MipLevels=1,.Format=(DXGI_FORMAT)19,.SampleDesc={1,0},
            .Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN,.Flags=D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL};
        D3D12_RESOURCE_ALLOCATION_INFO plain={0},info={0};
        CHECK(query(&plain,dev,1,1,&exact)==&plain&&plain.SizeInBytes!=UINT64_MAX);
        exact.Flags=(D3D12_RESOURCE_FLAGS)0x80300006u;
        CHECK(query(&info,dev,1,1,&exact)==&info&&info.SizeInBytes==plain.SizeInBytes&&info.Alignment==plain.Alignment);
        D3D12_HEAP_PROPERTIES hp={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
        void *unsupported=NULL;
        CHECK(FAILED(METHOD(dev,27,CreateRes)(dev,&hp,0,&exact,D3D12_RESOURCE_STATE_DEPTH_WRITE,NULL,&IID_ID3D12Resource,&unsupported))&&!unsupported);
        exact.Flags=(D3D12_RESOURCE_FLAGS)0xc0300006u;
        CHECK(query(&info,dev,1,1,&exact)==&info&&info.SizeInBytes==UINT64_MAX);
        CHECK(rows==128);
        printf("V07 GUEST REFERENCE_DEPTH_QUERY PASS rows=%u exact_size=%llu alignment=%llu creation_rejected=1 unknown_rejected=1\n",
            rows+1,(unsigned long long)plain.SizeInBytes,(unsigned long long)plain.Alignment);
    }
#endif
#if defined(WH_ENABLE_INTEGER_ATTACHMENT_CONTROL) && WH_ENABLE_INTEGER_ATTACHMENT_CONTROL == 1
    CHECK(integer_attachment_guest_control(dev,queue)==0);
#endif
#if defined(WH_ENABLE_FLOAT_ATTACHMENT_CONTROL) && WH_ENABLE_FLOAT_ATTACHMENT_CONTROL == 1
    CHECK(float_attachment_guest_control(dev,queue)==0);
    CHECK(aligned_mip_guest_control(dev,queue)==0);
    CHECK(single_mip_projection_control(dev,queue)==0);
#endif
    CHECK(packed_hdr_address_control(dev)==0);
    CHECK(general_xg_abi_matrix(dev)==0);
    CHECK(generic_mip_guest_control(dev,queue)==0);
    {
        D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=2560,.Height=1440,
            .DepthOrArraySize=1,.MipLevels=1,.Format=DXGI_FORMAT_B5G5R5A1_UNORM,.SampleDesc={1,0},
            .Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN,.Flags=(D3D12_RESOURCE_FLAGS)0x00300005u};
        D3D12_RESOURCE_ALLOCATION_INFO info={0};
        CHECK(METHOD(dev,25,NativeColorAllocation)(&info,dev,1,1,&rd)==&info);
        CHECK(info.SizeInBytes>=UINT64_C(7372800)&&info.Alignment>=65536&&info.SizeInBytes%info.Alignment==0);
        D3D12_HEAP_PROPERTIES hp={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
        void *image=NULL,*heap=NULL;
        CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&rd,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,&image)==S_OK&&image);
        D3D12_DESCRIPTOR_HEAP_DESC hd={.Type=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,.NumDescriptors=2};
        CHECK(METHOD(dev,14,BarrierCreateDescriptors)(dev,&hd,&IID_ID3D12DescriptorHeap,&heap)==S_OK&&heap);
        D3D12_CPU_DESCRIPTOR_HANDLE handle={.ptr=METHOD(heap,9,BarrierCpuHandle)(heap)};
        D3D12_SHADER_RESOURCE_VIEW_DESC srv={.Format=rd.Format,.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE2D,
            .Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,.Texture2D={.MipLevels=1}};
        METHOD(dev,18,NativeColorSrv)(dev,image,&srv,handle);
        uint32_t words[8];memcpy(words,(const void *)handle.ptr,sizeof(words));
        CHECK(((words[1]>>20)&511u)==134u);
        CHECK((words[3]&4095u)==(6u|(5u<<3)|(4u<<6)|(7u<<9)));
        D3D12_UNORDERED_ACCESS_VIEW_DESC uav={.Format=rd.Format,.ViewDimension=D3D12_UAV_DIMENSION_TEXTURE2D};
        D3D12_CPU_DESCRIPTOR_HANDLE uh={.ptr=handle.ptr+32};
        METHOD(dev,19,AddressedColorUav)(dev,image,NULL,&uav,uh);
        CHECK(!memcmp(words,(const void *)uh.ptr,sizeof(words)));
        CHECK(!METHOD(image,2,Release)(image));
        image=NULL;
        D3D12_RESOURCE_DESC invalid=rd;invalid.Flags=(D3D12_RESOURCE_FLAGS)0x40300005u;
        D3D12_RESOURCE_ALLOCATION_INFO rejected={0};
        CHECK(METHOD(dev,25,NativeColorAllocation)(&rejected,dev,1,1,&invalid)==&rejected&&rejected.SizeInBytes==UINT64_MAX);
        CHECK(info.SizeInBytes<=SIZE_MAX-info.Alignment);
        void *base=VirtualAlloc(NULL,(SIZE_T)(info.SizeInBytes+info.Alignment),MEM_RESERVE,PAGE_NOACCESS);
        CHECK(base);
        uintptr_t address=((uintptr_t)base+info.Alignment-1)&~(uintptr_t)(info.Alignment-1);
        NativeColorPlaceLayout place=METHOD(dev,133,NativeColorPlaceLayout);
        void *bad=NULL;
        CHECK(FAILED(place(dev,address+1,&rd,3,NULL,&IID_ID3D12Resource,&bad))&&!bad);
        CHECK(place(dev,address,&rd,3,NULL,&IID_ID3D12Resource,&image)==S_OK&&image);
        CHECK(FAILED(place(dev,address,&rd,3,NULL,&IID_ID3D12Resource,&bad))&&!bad);
        METHOD(dev,18,NativeColorSrv)(dev,image,&srv,handle);
        memcpy(words,(const void *)handle.ptr,sizeof(words));
        CHECK(((words[1]>>20)&511u)==134u&&(words[3]&4095u)==(6u|(5u<<3)|(4u<<6)|(7u<<9)));
        METHOD(dev,19,AddressedColorUav)(dev,image,NULL,&uav,uh);
        CHECK(!memcmp(words,(const void *)uh.ptr,sizeof(words)));
        CHECK(!METHOD(heap,2,Release)(heap));
        CHECK(!METHOD(image,2,Release)(image));
        image=NULL;
        CHECK(place(dev,address,&rd,6,NULL,&IID_ID3D12Resource,&image)==S_OK&&image);
        CHECK(!METHOD(image,2,Release)(image));
        CHECK(VirtualFree(base,0,MEM_RELEASE));
        printf("V07 GUEST PACKED_5551 PASS width=2560 height=1440 bytes=%llu alignment=%llu addressed=1 uav=1 reuse=1\n",(unsigned long long)info.SizeInBytes,(unsigned long long)info.Alignment);
    }
    CHECK(!METHOD(queue,2,Release)(queue));CHECK(!METHOD(dev,2,Release)(dev));FreeLibrary(xm);
    puts("V07 GUEST MICROTILE EXECUTION PASS cases=4 pixels=1843362");
    return 0;
}
/* General guest backing allocation metadata. All cases contain multiple
 * layers and mips, so they cannot fall through to the old single-tile path. */
static int general_xg_control(Factory create){
    uint32_t params[18]={[0]=0x20004,[2]=0x100000,[9]=1,[10]=1,[15]=0x20};
    void *dev=NULL;CHECK(create(NULL,params,&device11,&dev)==S_OK&&dev);
    const UINT layouts[]={256,257,258,261};
    const DXGI_FORMAT formats[]={DXGI_FORMAT_R8_UNORM,DXGI_FORMAT_R16G16B16A16_FLOAT,
        DXGI_FORMAT_R32_UINT,DXGI_FORMAT_R8G8B8A8_UNORM};
    const UINT texels[]={1,8,4,4};
    unsigned cases=0;
    for(unsigned l=0;l<4;l++)for(unsigned f=0;f<4;f++)for(unsigned shape=0;shape<2;shape++){
        UINT w=shape?33:17,h=shape?19:31;
        D3D12_RESOURCE_DESC rd={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=w,.Height=h,
            .DepthOrArraySize=3,.MipLevels=3,.Format=formats[f],.SampleDesc={1,0},
            .Layout=(D3D12_TEXTURE_LAYOUT)layouts[l],.Flags=(D3D12_RESOURCE_FLAGS)0x00300000u};
        D3D12_RESOURCE_ALLOCATION_INFO info={0};
        NativeColorAllocation query=METHOD(dev,25,NativeColorAllocation);
        CHECK(query(&info,dev,1,1,&rd)==&info);
        uint64_t minimum=0;
        for(unsigned m=0;m<3;m++)minimum+=(uint64_t)(w>>m)*(h>>m)*3*texels[f];
        UINT align=layouts[l]==261?4096:256;
        CHECK(info.SizeInBytes>=minimum&&info.SizeInBytes!=UINT64_MAX&&info.Alignment==align&&info.SizeInBytes%align==0);
        D3D12_RESOURCE_DESC invalid=rd;invalid.Flags=(D3D12_RESOURCE_FLAGS)0x80300000u;
        D3D12_RESOURCE_ALLOCATION_INFO bad={0};
        CHECK(query(&bad,dev,1,1,&invalid)==&bad&&bad.SizeInBytes==UINT64_MAX);
        void *image=NULL;
        D3D12_HEAP_PROPERTIES hp={.Type=D3D12_HEAP_TYPE_DEFAULT,.CreationNodeMask=1,.VisibleNodeMask=1};
        CHECK(METHOD(dev,27,CreateRes)(dev,&hp,0,&rd,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,&image)==S_OK&&image);
        CHECK(!METHOD(image,2,Release)(image));
        cases++;
    }
    CHECK(!METHOD(dev,2,Release)(dev));
    printf("V07 GENERAL_XG CONTROL PASS cases=%u layouts=4 formats=4 shapes=2 invalid=32 creation=32\n",cases);
    return 0;
}
int main(void){
    HMODULE dll=LoadLibraryW(L"d3d12_xs.dll");CHECK(dll);
    Factory create=(Factory)(Slot)GetProcAddress(dll,"D3D12XboxCreateDevice");
    ConfigureVm configure=(ConfigureVm)(Slot)GetProcAddress(dll,"D3D12ConfigureVirtualMemoryX");
    uint32_t vm[8]={0,1};
    CHECK(create&&configure&&configure(vm)==(HRESULT)0x10000000);
    if(getenv("WORMHOLE_TEST_GENERAL_XG"))return general_xg_control(create);
    if(getenv("WORMHOLE_TEST_MICROTILE_EXECUTION"))return microtile_execution_control(create);
    if(getenv("WORMHOLE_TEST_MICROTILE"))return microtile_query_control(create);
    if(getenv("WORMHOLE_TEST_ADDRESSED_COLOR"))return addressed_color_control(create);
    if(getenv("WORMHOLE_TEST_NATIVE_COLOR_SRV"))return native_color_srv_control(create);
    if(getenv("WORMHOLE_TEST_TIMESTAMP_BASE"))return base_control(create);
    uint32_t params[18]={[0]=0x20004,[2]=0x100000,[9]=1,[10]=1,[15]=0x20};
    void *dev=NULL;CHECK(create(NULL,params,&device11,&dev)==S_OK&&dev);
    UINT64 expected=0;
    for(unsigned i=0;i<6;i++){
        void *q=NULL;
        if(i<2){
            D3D12_COMMAND_QUEUE_DESC desc={.Type=i?D3D12_COMMAND_LIST_TYPE_COPY:D3D12_COMMAND_LIST_TYPE_DIRECT};
            CHECK(METHOD(dev,8,CreateQueue)(dev,&desc,&IID_ID3D12CommandQueue,&q)==S_OK&&q);
        }else{
            uint32_t desc[4]={D3D12_COMMAND_LIST_TYPE_COMPUTE,0,i-2,0};
            CHECK(METHOD(dev,48,ComputeQueue)(dev,desc,&IID_ID3D12CommandQueue,&q)==S_OK&&q);
        }
        UINT64 hz=0,repeat=UINT64_MAX;
        Frequency frequency=METHOD(q,18,Frequency);
        CHECK(frequency(q,NULL)==E_POINTER);
        CHECK(frequency(q,&hz)==S_OK&&hz);
        CHECK(frequency(q,&repeat)==S_OK&&repeat==hz);
        if(i==0)expected=hz;else CHECK(hz==expected);
        Calibration calibrate=METHOD(q,19,Calibration);
        UINT64 gpu=UINT64_MAX,cpu=UINT64_MAX;
        CHECK(calibrate(q,NULL,&cpu)==E_INVALIDARG&&cpu==UINT64_MAX);
        CHECK(calibrate(q,&gpu,&gpu)==E_INVALIDARG&&gpu==UINT64_MAX);
        LARGE_INTEGER before,after;
        CHECK(QueryPerformanceCounter(&before));
        HRESULT calibrated=calibrate(q,&gpu,&cpu);
        CHECK(QueryPerformanceCounter(&after));
        if(calibrated==S_OK){
            CHECK(cpu>=(UINT64)before.QuadPart&&cpu<=(UINT64)after.QuadPart);
            printf("V07 GUEST_CLOCK_CALIBRATION PASS queue=%u\n",i);
        }else{
            CHECK(calibrated==E_NOTIMPL&&gpu==UINT64_MAX&&cpu==UINT64_MAX);
            printf("V07 GUEST_CLOCK_CALIBRATION UNSUPPORTED queue=%u\n",i);
        }
        if(i==0||i==2){
            D3D12_COMMAND_LIST_TYPE type=i==0?D3D12_COMMAND_LIST_TYPE_DIRECT:D3D12_COMMAND_LIST_TYPE_COMPUTE;
            CHECK(!query_control(dev,q,type,1));CHECK(!address_control(dev,q,type,1));
            if(getenv("WORMHOLE_TEST_EXTERNAL_TIMESTAMP"))CHECK(!external_control(dev,q,type));
        }
        CHECK(!METHOD(q,2,Release)(q));
    }
    CHECK(!METHOD(dev,2,Release)(dev));
    printf("V07 RETAIL_TIMESTAMP_FREQUENCY PASS queues=6 hz=%llu\n",(unsigned long long)expected);
    puts("V07 RETAIL TIMESTAMP CONTROL PASS");
    return 0;
}
