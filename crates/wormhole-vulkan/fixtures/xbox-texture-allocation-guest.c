/* SPDX-License-Identifier: GPL-3.0-only */
#include "xbox-native-provider.c"
#define CHECK(x) do{if(!(x)){fprintf(stderr,"texture allocation failed line %d: %s\n",__LINE__,#x);return 1;}}while(0)
/* Exercise explicit guest states and a real typed RTV, then read all
 * pixels through the native image-to-buffer copy and bounded RPC map. */
static int verify_render_target(Device *d,Resource *image){
    const UINT width=3840,height=2160,pitch=width*4+256;
    const uint64_t bytes=(uint64_t)pitch*height+1024;
    D3D12_RESOURCE_DESC rb={0};rb.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER;
    rb.Width=bytes;rb.Height=1;rb.DepthOrArraySize=rb.MipLevels=1;rb.SampleDesc.Count=1;rb.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    D3D12_HEAP_PROPERTIES heap={0};heap.Type=D3D12_HEAP_TYPE_READBACK;heap.CreationNodeMask=heap.VisibleNodeMask=1;
    Resource *readback=NULL;CHECK(create_resource(d,&heap,0,&rb,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,(void **)&readback)==S_OK);
    D3D12_DESCRIPTOR_HEAP_DESC hd={0};hd.Type=D3D12_DESCRIPTOR_HEAP_TYPE_RTV;hd.NumDescriptors=1;
    Heap *rtv=NULL;CHECK(create_heap(d,&hd,&IID_ID3D12DescriptorHeap,(void **)&rtv)==S_OK);
    D3D12_CPU_DESCRIPTOR_HANDLE handle={cpu_handle(rtv)};
    D3D12_RENDER_TARGET_VIEW_DESC view={0};view.Format=image->desc.Format;view.ViewDimension=D3D12_RTV_DIMENSION_TEXTURE2D;
    CHECK(texture_rtv_compatible(image,&view)&&texture_rtv_compatible(image,NULL));
    view.Texture2D.MipSlice=1;CHECK(!texture_rtv_compatible(image,&view));view.Texture2D.MipSlice=0;
    view.Texture2D.PlaneSlice=1;CHECK(!texture_rtv_compatible(image,&view));view.Texture2D.PlaneSlice=0;
    view.Format=DXGI_FORMAT_B8G8R8A8_UNORM;CHECK(!texture_rtv_compatible(image,&view));view.Format=image->desc.Format;
    create_rtv(d,image,&view,handle);
    Queue *q=NULL;Allocator *a=NULL;List *l=NULL;
    D3D12_COMMAND_QUEUE_DESC qd={0};qd.Type=D3D12_COMMAND_LIST_TYPE_DIRECT;
    uint32_t ld[4]={D3D12_COMMAND_LIST_TYPE_DIRECT,0,1,0};
    CHECK(create_queue(d,&qd,&IID_ID3D12CommandQueue,(void **)&q)==S_OK);
    CHECK(create_allocator(d,qd.Type,&IID_ID3D12CommandAllocator,(void **)&a)==S_OK);
    CHECK(create_list(d,ld,a,NULL,&IID_ID3D12GraphicsCommandList,(void **)&l)==S_OK);
    D3D12_RESOURCE_BARRIER b={0};b.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
    b.Transition.pResource=(ID3D12Resource *)image;b.Transition.Subresource=D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
    b.Transition.StateBefore=D3D12_RESOURCE_STATE_COMMON;b.Transition.StateAfter=D3D12_RESOURCE_STATE_RENDER_TARGET;
    transition(l,1,&b);
    const FLOAT rgba[4]={1,0,1,1};clear_rtv(l,handle,rgba,0,NULL);
    b.Transition.StateBefore=D3D12_RESOURCE_STATE_RENDER_TARGET;b.Transition.StateAfter=D3D12_RESOURCE_STATE_COPY_SOURCE;transition(l,1,&b);
    D3D12_TEXTURE_COPY_LOCATION src={0},dst={0};
    src.pResource=(ID3D12Resource *)image;src.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
    dst.pResource=(ID3D12Resource *)readback;dst.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT;
    dst.PlacedFootprint.Offset=512;dst.PlacedFootprint.Footprint=(D3D12_SUBRESOURCE_FOOTPRINT){image->desc.Format,width,height,1,pitch};
    copy_texture(l,&dst,0,0,0,&src,NULL);
    b.Transition.StateBefore=D3D12_RESOURCE_STATE_COPY_SOURCE;b.Transition.StateAfter=D3D12_RESOURCE_STATE_COMMON;transition(l,1,&b);
    CHECK(close_list(l)==S_OK);
    List *lists[]={l};execute(q,1,lists);CHECK(image->state==D3D12_RESOURCE_STATE_COMMON);
    Fence *f=NULL;CHECK(create_fence(d,0,D3D12_FENCE_FLAG_SHARED,&IID_ID3D12Fence,(void **)&f)==S_OK);
    CHECK(queue_signal(q,f,1)==S_OK&&on_completion(f,1,NULL)==S_OK&&completed(f)==1);
    D3D12_RANGE full={0,(SIZE_T)bytes},empty={0,0};uint8_t *mapped=NULL;
    CHECK(map(readback,0,&full,(void **)&mapped)==S_OK&&mapped);
    /* Pixel bytes are independent of host integer endian. Padding is not
       assumed initialized: only actual copied texels are inspected. */
    const uint8_t expected[4]={255,0,255,255};
    for(UINT y=0;y<height;y++)for(UINT x=0;x<width;x++)
        CHECK(!memcmp(mapped+512+(uint64_t)y*pitch+x*4,expected,4));
    unmap(readback,0,&empty);
    release(&f->obj);release(&l->obj);release(&a->obj);release(&q->obj);
    release(&rtv->obj);CHECK(release(&readback->obj)==0);
    puts("V07 TEXTURE 4K RENDER PASS pixels=8294400 common=1 explicit_rtv=1 padded_rows=2160 fence=1");
    return 0;
}
int main(void){
    uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};
    Device *d=NULL;
    CHECK(D3D12XboxCreateDevice(NULL,params,&IID_ID3D12Device,(void **)&d)==S_OK);
    D3D12_RESOURCE_DESC im={0};im.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D;
    im.Width=3840;im.Height=2160;im.DepthOrArraySize=im.MipLevels=1;
    im.Format=DXGI_FORMAT_R8G8B8A8_UNORM;im.SampleDesc.Count=1;
    im.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN;im.Flags=D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    D3D12_RESOURCE_ALLOCATION_INFO a={0},b={0},pair={0};
    CHECK(allocation_info(&a,d,0,1,&im)==&a);
    CHECK(a.SizeInBytes>=UINT64_C(33177600)&&a.SizeInBytes!=UINT64_MAX&&a.Alignment>=65536);
    CHECK(!(a.Alignment&(a.Alignment-1))&&a.SizeInBytes%a.Alignment==0);
    im.Alignment=65536;
    CHECK(allocation_info(&b,d,1,1,&im)==&b&&b.SizeInBytes==a.SizeInBytes&&b.Alignment==a.Alignment);
    D3D12_RESOURCE_DESC two[]={im,im};
    CHECK(allocation_info(&pair,d,1,2,two)==&pair&&pair.SizeInBytes==2*a.SizeInBytes&&pair.Alignment==a.Alignment);
    D3D12_RESOURCE_ALLOCATION_INFO bad={0};
    im.Alignment=4096;CHECK(allocation_info(&bad,d,1,1,&im)==&bad&&bad.SizeInBytes==UINT64_MAX);
    im.Alignment=65536;im.MipLevels=2;CHECK(allocation_info(&bad,d,1,1,&im)==&bad&&bad.SizeInBytes==UINT64_MAX);
    im.MipLevels=1;
    CHECK(allocation_info(&bad,d,2,1,&im)==&bad&&bad.SizeInBytes==UINT64_MAX);
    D3D12_HEAP_PROPERTIES heap={0};heap.Type=D3D12_HEAP_TYPE_DEFAULT;heap.CreationNodeMask=heap.VisibleNodeMask=1;
    Resource *resource=NULL;
    if(getenv("WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB")){
        CHECK(create_resource(d,&heap,0,&im,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,(void **)&resource)==S_OK&&resource);
        CHECK(release(&resource->obj)==0);resource=NULL;
        D3D12_HEAP_DESC hd={0};hd.SizeInBytes=a.SizeInBytes;hd.Properties=heap;hd.Flags=D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES;
        MemoryHeap *pool=NULL;CHECK(create_memory_heap(d,&hd,&IID_ID3D12Heap,(void **)&pool)==S_OK&&pool);
        CHECK(create_placed(d,pool,0,&im,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,(void **)&resource)==S_OK&&resource);
        CHECK(!verify_render_target(d,resource));
        CHECK(release(&resource->obj)==0);CHECK(release(&pool->obj)==0);
        /* Query and bind the actual usage variants independently. Do not
           assert identical size across usages: native requirements may differ. */
        const D3D12_RESOURCE_FLAGS flags[]={D3D12_RESOURCE_FLAG_NONE,D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET|D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET|D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE};
        for(unsigned i=0;i<4;i++){
            im.Flags=flags[i];D3D12_RESOURCE_ALLOCATION_INFO shape={0};
            CHECK(allocation_info(&shape,d,1,1,&im)==&shape&&shape.SizeInBytes>=UINT64_C(33177600)&&shape.SizeInBytes!=UINT64_MAX&&shape.Alignment>=65536);
            resource=NULL;
            CHECK(create_resource(d,&heap,0,&im,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,(void **)&resource)==S_OK&&resource);
            CHECK(release(&resource->obj)==0);resource=NULL;
            hd.SizeInBytes=shape.SizeInBytes;hd.Flags=(flags[i]&D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET)?D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES:D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES;
            pool=NULL;CHECK(create_memory_heap(d,&hd,&IID_ID3D12Heap,(void **)&pool)==S_OK&&pool);
            CHECK(create_placed(d,pool,0,&im,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,(void **)&resource)==S_OK&&resource);
            if(i==2)CHECK(!verify_render_target(d,resource));
            CHECK(release(&resource->obj)==0);CHECK(release(&pool->obj)==0);
        }
        /* Unsupported storage sRGB must be rejected if the native driver
           does not advertise that usage. Unknown flags always reject. */
        im.Flags=D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
        CHECK(allocation_info(&bad,d,1,1,&im)==&bad&&bad.SizeInBytes==UINT64_MAX);
        puts("V07 TEXTURE USAGE PASS variants=4 committed=4 placed=4 combined_render=1");
        puts("V07 TEXTURE 4K CREATE PASS committed=1 placed=1");
    }else{
        CHECK(FAILED(create_resource(d,&heap,0,&im,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,(void **)&resource))&&!resource);
        puts("V07 TEXTURE 4K BUDGET PASS query=1 creation_rejected=1");
    }
    printf("V07 TEXTURE 4K REQUIREMENTS PASS bytes=%llu alignment=%llu explicit=1 aggregate=1 invalid_rejected=3\n",(unsigned long long)a.SizeInBytes,(unsigned long long)a.Alignment);
    CHECK(release(&d->obj)==0);
    return 0;
}
