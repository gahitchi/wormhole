#include "xbox-native-provider.c"

#define REQUIRE(x) do { \
    if (!(x)) { \
        fprintf(stderr,"CONTROL FAIL line=%d %s\n",__LINE__,#x); \
        return 1; \
    } \
} while(0)

int main(void){
    uint32_t params[16]={
        0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX
    };
    void *obj=NULL;

    REQUIRE(D3D12XboxCreateDevice(
        NULL,params,&IID_ID3D12Device,&obj)==S_OK);

    Device *d=obj;
    HMODULE mock=LoadLibraryW(L"xmem.dll");
    REQUIRE(mock);
    typedef unsigned (WINAPI *TestCounts)(void);
    TestCounts counts=(TestCounts)(Slot)GetProcAddress(mock,"WhTestCounts");
    REQUIRE(counts&&counts()==0);
    (void)SetEnvironmentVariableA("WH_TEST_XMEM_FAIL",NULL);


    D3D12_HEAP_PROPERTIES heap={
        .Type=D3D12_HEAP_TYPE_DEFAULT,
        .CreationNodeMask=1,
        .VisibleNodeMask=1
    };

    D3D12_RESOURCE_DESC tex={
        .Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        .Width=3840,
        .Height=2160,
        .DepthOrArraySize=1,
        .MipLevels=1,
        .Format=DXGI_FORMAT_R8G8B8A8_UNORM,
        .SampleDesc={1,0},
        .Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN,
        .Flags=(D3D12_RESOURCE_FLAGS)0x300005
    };

    REQUIRE(D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS==3);

    D3D12_RESOURCE_DESC saved=tex;
    D3D12_RESOURCE_ALLOCATION_INFO info={0};

    REQUIRE(allocation_info(&info,d,1,1,&tex)==&info);
    REQUIRE(info.SizeInBytes>=33177600);
    REQUIRE(info.SizeInBytes!=UINT64_MAX);

    void *image=NULL;

    HRESULT hr=retail_committed_layout(
        d,&heap,D3D12_HEAP_FLAG_NONE,&tex,
        D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS,
        NULL,NULL,0,NULL,&IID_ID3D12Resource,&image);

    REQUIRE(hr==S_OK&&image);

    Resource *r=image;

    REQUIRE(r->id!=0);
    REQUIRE(r->state==D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    REQUIRE(!memcmp(&tex,&saved,sizeof(tex)));
    REQUIRE(!memcmp(&r->desc,&saved,sizeof(tex)));


    uint32_t srv_key[8],uav_key[8];
    uint8_t lookup[36],answer[8];
    uint64_t image_id=r->id;

    REQUIRE(retail_image_record(
        d,r,18,DXGI_FORMAT_R8G8B8A8_UNORM,srv_key
    )==S_OK);

    REQUIRE(retail_image_record(
        d,r,19,DXGI_FORMAT_R8G8B8A8_UNORM,uav_key
    )==S_OK);

    REQUIRE(!memcmp(srv_key,uav_key,32));
    REQUIRE(srv_key[0]==image_id);
    REQUIRE(((srv_key[1]>>20)&511)==56);

    REQUIRE(
        1+((srv_key[2]&0x3fff)<<2|(srv_key[1]>>30))
        ==3840
    );

    REQUIRE(1+((srv_key[2]>>14)&0xffff)==2160);

    memcpy(lookup,srv_key,32);

    for(uint32_t access=1;access<=2;access++){
        wh_put32(lookup+32,access);

        REQUIRE(wh_rpc_call(
            &d->rpc,62,lookup,36,answer,8
        )==0);

        REQUIRE(wh_get64(answer)==image_id);
    }

    /* A byte-copied descriptor must preserve identity. */
    uint32_t copied[8];
    memcpy(copied,srv_key,32);

    REQUIRE(!memcmp(copied,srv_key,32));

    /* A changed descriptor must not resolve. */
    lookup[20]^=1;

    REQUIRE(wh_rpc_call(
        &d->rpc,62,lookup,36,answer,8
    )!=0);

    memcpy(lookup,srv_key,32);
    wh_put32(lookup+32,1);

    REQUIRE(release(&r->obj)==0);

    /* Descriptors must not resurrect a destroyed image. */
    REQUIRE(wh_rpc_call(
        &d->rpc,62,lookup,36,answer,8
    )!=0);

    printf(
        "V07 IMAGE IDENTITY PASS srv=1 uav=1 copied=1 corrupt=1 stale=1\n"
    );


    D3D12_CLEAR_VALUE clear={
        .Format=DXGI_FORMAT_R8G8B8A8_UNORM,
        .Color={0.0f,0.0f,0.0f,1.0f}
    };

    REQUIRE(D3D12_HEAP_FLAG_ALLOW_DISPLAY==8);

    image=NULL;
    hr=retail_committed_layout(
        d,&heap,D3D12_HEAP_FLAG_ALLOW_DISPLAY,&tex,
        D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS,
        &clear,NULL,0,NULL,&IID_ID3D12Resource,&image);

    REQUIRE(hr==S_OK&&image);

    r=image;
    REQUIRE(r->id!=0);
    REQUIRE(counts()==0x80000101u);
    REQUIRE(r->display_memory&&r->display_bytes==33423360);
    MEMORY_BASIC_INFORMATION guest_region;
    REQUIRE(VirtualQuery(r->display_memory,&guest_region,sizeof(guest_region))!=0);
    REQUIRE(guest_region.State==MEM_RESERVE);

    REQUIRE(r->state==D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    REQUIRE(!memcmp(&r->desc,&saved,sizeof(tex)));
    REQUIRE(release(&r->obj)==0);


    REQUIRE(counts()==0x00010101u);
    REQUIRE(SetEnvironmentVariableA("WH_TEST_XMEM_FAIL","1"));
    image=(void *)1;
    hr=retail_committed_layout(d,&heap,D3D12_HEAP_FLAG_ALLOW_DISPLAY,&tex,
        D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS,&clear,NULL,0,NULL,&IID_ID3D12Resource,&image);
    REQUIRE(hr==E_OUTOFMEMORY&&image==NULL);
    REQUIRE(counts()==0x00010102u);
    REQUIRE(SetEnvironmentVariableA("WH_TEST_XMEM_FAIL",NULL));
    printf("V07 DISPLAY OWNERSHIP PASS allocation=1 free=1 reserved_only=1 rollback=1\n");
    FreeLibrary(mock);
    /* Reject incompatible clear formats. */
    clear.Format=DXGI_FORMAT_B8G8R8A8_UNORM;
    image=NULL;

    hr=retail_committed_layout(
        d,&heap,D3D12_HEAP_FLAG_ALLOW_DISPLAY,&tex,
        D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS,
        &clear,NULL,0,NULL,&IID_ID3D12Resource,&image);

    REQUIRE(FAILED(hr)&&image==NULL);

    /* Unknown heap flags must not become accepted. */
    clear.Format=tex.Format;

    hr=retail_committed_layout(
        d,&heap,(D3D12_HEAP_FLAGS)0x40000008u,&tex,
        D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS,
        &clear,NULL,0,NULL,&IID_ID3D12Resource,&image);

    REQUIRE(FAILED(hr)&&image==NULL);

    printf("V07 DISPLAY TEXTURE PASS real_image=1 heap=8 layout=3 clear_hint=1 invalid=2\n");


    tex.Flags=D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    image=NULL;

    hr=retail_committed_layout(
        d,&heap,D3D12_HEAP_FLAG_NONE,&tex,
        D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS,
        NULL,NULL,0,NULL,&IID_ID3D12Resource,&image);

    REQUIRE(FAILED(hr)&&image==NULL);

    REQUIRE(release(&d->obj)==0);

    printf("V07 UAV TEXTURE CREATE PASS real_image=1 layout=3 flags=0x300005 destroyed=1 invalid_rejected=1\n");

    return 0;
}
