/* SPDX-License-Identifier: GPL-3.0-only */
/* Actual guest provider -> authenticated RPC -> native Vulkan readback.
 * Public synthetic shader only; no title assets or mocked RPC calls. */
#include "xbox-native-provider.c"
#define CHECK(x) do{if(!(x)){fprintf(stderr,"V07 GUEST E2E FAIL line=%d %s\n",__LINE__,#x);return 1;}}while(0)
#define CALL(op,b,n,out,on) CHECK(!wh_rpc_call(&d.rpc,op,b,n,out,on))
int main(void){
    CHECK(!_putenv("WORMHOLE_NATIVE_RETAIL_TYPED_GUEST=1"));
    Device d={0};d.obj.refs=1;d.compute_enabled=1;d.inline_roots=1;
    CHECK(wh_rpc_connect(&d.rpc));uint8_t b[544]={0},reply[8];
    const char *test_mode=getenv("WH_PUBLIC_TEXTURE_MODE");
    const int present=test_mode&&!strcmp(test_mode,"mixed-present");
    unsigned depth_profile=0;
    if(test_mode){
        if(!strcmp(test_mode,"mixed-depth-draw"))depth_profile=1;
        else if(!strcmp(test_mode,"mixed-depth-lequal"))depth_profile=2;
        else if(!strcmp(test_mode,"mixed-depth-greater"))depth_profile=3;
        else if(!strcmp(test_mode,"mixed-depth-gequal"))depth_profile=4;
        else if(!strcmp(test_mode,"mixed-depth-less-read"))depth_profile=5;
        else if(!strcmp(test_mode,"mixed-depth-greater-read"))depth_profile=6;
    }
    const int depth_draw=depth_profile!=0;
    if(depth_draw){
        D3D12_DEPTH_STENCIL_DESC ds={0};ds.DepthEnable=TRUE;
        const D3D12_COMPARISON_FUNC funcs[]={D3D12_COMPARISON_FUNC_LESS,D3D12_COMPARISON_FUNC_LESS_EQUAL,
            D3D12_COMPARISON_FUNC_GREATER,D3D12_COMPARISON_FUNC_GREATER_EQUAL,D3D12_COMPARISON_FUNC_LESS,D3D12_COMPARISON_FUNC_GREATER};
        for(unsigned i=0;i<6;i++){
            ds.DepthFunc=funcs[i];ds.DepthWriteMask=i<4?D3D12_DEPTH_WRITE_MASK_ALL:D3D12_DEPTH_WRITE_MASK_ZERO;
            CHECK(retail_depth_profile(&ds,DXGI_FORMAT_D32_FLOAT_S8X24_UINT)==i+1);
        }
        ds.StencilEnable=TRUE;CHECK(!retail_depth_profile(&ds,DXGI_FORMAT_D32_FLOAT_S8X24_UINT));
    }
    const int raster=present||depth_draw||(test_mode&&!strcmp(test_mode,"mixed-raster"));
    const int depth=test_mode&&!strcmp(test_mode,"mixed-depth");
    const int msaa=test_mode&&!strcmp(test_mode,"mixed-msaa");
    if(raster)wh_put32(b,34); // graphics + buffer device address
    else if(msaa||depth)wh_put32(b,2);
    CALL(1,b,4,NULL,0);
    FILE *f=fopen("request.bin","rb");CHECK(f);
    size_t n=fread(b,1,sizeof(b),f);CHECK(!ferror(f)&&feof(f));fclose(f);
    CHECK(n>8&&n==8+(size_t)wh_get32(b)+wh_get32(b+4));
    Root *root=calloc(1,sizeof(*root)+wh_get32(b));CHECK(root);
    root->obj=(Obj){.refs=1,.kind=ROOT,.parent=&d};root->compute=1;root->metadata_only=1;
    root->len=wh_get32(b);memcpy(root->bytes,b+8,root->len);
    CALL(71,b,n,reply,8);
    Pipeline pipeline={0};pipeline.obj=(Obj){.refs=1,.kind=PIPELINE,.parent=&d};
    pipeline.root=root;pipeline.compute=1;pipeline.retail_compute=1;pipeline.id=wh_get64(reply);
    CHECK(!_putenv("WORMHOLE_NATIVE_RETAIL_TYPED_ADDRESS_SYNC=1"));
    CHECK(!_putenv("WORMHOLE_NATIVE_RETAIL_TYPED_TEXTURE_SYNC=1"));
    CHECK(!_putenv("WORMHOLE_NATIVE_XG_CONTROL=1"));
    const char *mode=getenv("WH_PUBLIC_TEXTURE_MODE");
    const int xmem=getenv("WH_PUBLIC_XMEM")!=NULL;
    CHECK(!xmem||(mode&&!strcmp(mode,"mixed-buffer")));
    typedef BOOL (WINAPI *MapPage)(uint64_t,uint64_t);
    typedef uint64_t (WINAPI *PageStat)(unsigned,uint64_t);
    HMODULE xmodule=NULL;MapPage map_page=NULL;PageStat page_stat=NULL;
    if(xmem){
        WCHAR path[MAX_PATH];DWORD n=GetFullPathNameW(L"xmem.dll",MAX_PATH,path,NULL);CHECK(n&&n<MAX_PATH);
        xmodule=LoadLibraryW(path);CHECK(xmodule);
        map_page=(MapPage)(Slot)GetProcAddress(xmodule,"fixture_map");
        page_stat=(PageStat)(Slot)GetProcAddress(xmodule,"fixture_stat");CHECK(map_page&&page_stat);
        d.xmem_access=d.xmem_writeback=1;
    }
    const int external_buffer=raster||(mode&&!strcmp(mode,"mixed-buffer"));
    const int mixed=depth||msaa||external_buffer||(mode&&!strcmp(mode,"mixed"));
    if(mixed)CHECK(!_putenv("WORMHOLE_NATIVE_RETAIL_TYPED_MIXED=1"));
    const int tiled=mode&&(!strcmp(mode,"tiled-plane")||!strcmp(mode,"tiled-array"));
    const int array=tiled&&!strcmp(mode,"tiled-array");
    const int raw=tiled||(mode&&(!strcmp(mode,"raw-line")||!strcmp(mode,"raw-plane")));
    const int plane=tiled||(raw&&!strcmp(mode,"raw-plane"));
    BYTE *memory[5]={0},*guest_memory[5]={0},*retired[5]={0};Resource *images[2]={0};
    unsigned memories=present?5u:external_buffer?4u:3u;
    for(unsigned i=0;i<memories;i++){
        memory[i]=VirtualAlloc(NULL,65536,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);CHECK(memory[i]);
        guest_memory[i]=memory[i];
        if(xmem){
            guest_memory[i]=VirtualAlloc(NULL,65536,MEM_RESERVE,PAGE_NOACCESS);CHECK(guest_memory[i]);
            CHECK(map_page((uintptr_t)guest_memory[i],(uintptr_t)memory[i]));
        }
    }
    uint64_t extent[2],align;
    for(unsigned i=0;i<2;i++){
        D3D12_RESOURCE_DESC shape={.Dimension=(!i&&plane)?D3D12_RESOURCE_DIMENSION_TEXTURE2D:D3D12_RESOURCE_DIMENSION_TEXTURE1D,
            .Width=(!i&&tiled)?1:8,.Height=(!i&&plane&&!tiled)?2:1,.DepthOrArraySize=(!i&&array)?3:1,.MipLevels=1,
            .Format=DXGI_FORMAT_R32G32B32A32_FLOAT,.SampleDesc={1,0},.Layout=(D3D12_TEXTURE_LAYOUT)((!i&&tiled)?261:256),
            .Flags=i?D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS:(!i&&tiled)?(D3D12_RESOURCE_FLAGS)0x00300000u:0};
        CHECK(SUCCEEDED(retail_xg_requirements(&d,&shape,&extent[i],&align)));
        CHECK(extent[i]>128&&extent[i]<=65536&&align==((!i&&tiled)?4096:256));
        if(!i&&tiled)CHECK(extent[i]==(array?12288:4096));
        CHECK(SUCCEEDED(retail_address_texture(&d,(uintptr_t)guest_memory[i],&shape,
            i?D3D12_RESOURCE_STATE_UNORDERED_ACCESS:D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,NULL,&IID_ID3D12Resource,(void **)&images[i])));
        memset(memory[i],i?0x5a:0xa5,(size_t)extent[i]);
    }
    D3D12_RESOURCE_DESC shape={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=1024,.Height=1,.DepthOrArraySize=1,.MipLevels=1,
        .SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    Resource *cb=NULL;
    CHECK(SUCCEEDED(retail_address_buffer(&d,(uintptr_t)guest_memory[2],&shape,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,(void **)&cb)));
    Resource *external=NULL;
    if(external_buffer){
        D3D12_RESOURCE_DESC ext_shape=shape;ext_shape.Width=8192;
        CHECK(SUCCEEDED(retail_address_buffer(&d,(uintptr_t)guest_memory[3],&ext_shape,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,(void **)&external)));
        DWORD protection;CHECK(VirtualProtect(memory[3]+4096,4096,PAGE_NOACCESS,&protection));
        // Rejected preflights must not upload, copy, or modify either shadow.
        Copy bad={external,external,128,144,32};CHECK(FAILED(mixed_copy_preflight(&bad)));
        bad=(Copy){external,cb,4096,256,32};CHECK(FAILED(mixed_copy_preflight(&bad)));
        bad=(Copy){cb,external,256,4096,32};CHECK(FAILED(mixed_copy_preflight(&bad)));
        bad=(Copy){external,cb,128,256,32};CHECK(SUCCEEDED(mixed_copy_preflight(&bad)));
        Resource *alias=NULL;ext_shape.Width=32;
        CHECK(SUCCEEDED(retail_address_buffer(&d,(uintptr_t)guest_memory[3]+144,&ext_shape,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,(void **)&alias)));
        bad=(Copy){external,alias,128,0,32};CHECK(FAILED(mixed_copy_preflight(&bad)));
        release(&alias->obj);
    }
    uint32_t records[32]={0};Heap heap={0};heap.obj=(Obj){.refs=1,.kind=HEAP,.parent=&d};
    heap.base=(uintptr_t)records;heap.desc.Type=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
    heap.desc.Flags=D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE;heap.desc.NumDescriptors=4;
    heap.free_arena=(DescriptorFree)(uintptr_t)1;d.heaps=&heap;
    uint32_t raw_words[8]={0};
    if(raw){
        XboxAddressSrv view={0};view.address=(uintptr_t)guest_memory[0];
        view.view.Format=images[0]->desc.Format;view.view.Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING;
        if(tiled&&!array){view.view.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE2D;view.view.Texture2D.MipLevels=1;}
        else if(plane){view.view.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE2DARRAY;view.view.Texture2DArray.MipLevels=1;
            view.view.Texture2DArray.ArraySize=array?2:1;view.view.Texture2DArray.FirstArraySlice=array?1:0;}
        else{view.view.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE1DARRAY;view.view.Texture1DArray.MipLevels=1;view.view.Texture1DArray.ArraySize=1;}
        // The title may copy this record inline to another heap slot.
        retail_address_srv(&d,&images[0]->desc,&view,(D3D12_CPU_DESCRIPTOR_HANDLE){.ptr=heap.base+32});
        memcpy(records+16,records+8,32);memset(records+8,0,32);memcpy(raw_words,records+16,32);
        CHECK(!images[0]->typed_registered);
    }else retail_srv(&d,images[0],NULL,(D3D12_CPU_DESCRIPTOR_HANDLE){.ptr=heap.base+64});
    retail_uav(&d,images[1],NULL,NULL,(D3D12_CPU_DESCRIPTOR_HANDLE){.ptr=heap.base});
    D3D12_CONSTANT_BUFFER_VIEW_DESC desc={.BufferLocation=(uintptr_t)guest_memory[2]+256,.SizeInBytes=32};
    retail_cbv(&d,&desc,(D3D12_CPU_DESCRIPTOR_HANDLE){.ptr=heap.base+96});
    CHECK((raw||images[0]->typed_registered)&&images[1]->typed_registered&&cb->typed_registered);
    Allocator alloc={0};alloc.obj=(Obj){.refs=1,.kind=ALLOC,.parent=&d};alloc.type=(raster||msaa||depth)?D3D12_COMMAND_LIST_TYPE_DIRECT:D3D12_COMMAND_LIST_TYPE_COMPUTE;
    List list={0};list.obj=(Obj){.vt=retail_list6_vt,.refs=1,.kind=LIST,.parent=&d};list.phase=OPEN;list.allocator=&alloc;
    bind_compute_root(&list,root);bind_pipeline(&list,&pipeline);
    Heap *heaps[]={&heap};bind_descriptor_heaps(&list,1,heaps);
    bind_compute_table(&list,0,(D3D12_GPU_DESCRIPTOR_HANDLE){.ptr=heap.base});
    if(raw){
        TypedSnapshot *invalid=NULL;
        records[18]^=1;CHECK(FAILED(capture_typed_guest(&list,&invalid))&&!invalid);records[18]^=1;
        if(tiled){
            CHECK(!retail_xg_srv_words(&images[0]->desc,(uintptr_t)guest_memory[2],D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,array?13:9,array?1:0,array?2:1,records+16));
        }else CHECK(typed_linear_address_words(&images[0]->desc,(uintptr_t)guest_memory[2],records+16));
        CHECK(FAILED(capture_typed_guest(&list,&invalid))&&!invalid);
        if(tiled){
            memcpy(records+16,raw_words,32);
            // Same virtual range with a second resource is ambiguous even
            // when only one exact raw descriptor encoding matches it.
            Resource *alias=NULL;D3D12_RESOURCE_DESC alias_shape=images[0]->desc;alias_shape.Width=2;
            CHECK(SUCCEEDED(retail_address_texture(&d,(uintptr_t)guest_memory[0],&alias_shape,D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,NULL,&IID_ID3D12Resource,(void **)&alias)));
            CHECK(FAILED(capture_typed_guest(&list,&invalid))&&!invalid);
            release(&alias->obj);
            if(array){
                records[20]=(2u<<16)|3u;CHECK(FAILED(capture_typed_guest(&list,&invalid))&&!invalid);
            }
        }
        memcpy(records+16,raw_words,32);
        CHECK(images[0]->obj.refs==1);
    }
    Root *raster_root=NULL;Pipeline raster_pipeline={0};Resource target={0};Resource *external_present=NULL;
    if(present){
        D3D12_RESOURCE_DESC pshape={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=4,.Height=2,.DepthOrArraySize=1,.MipLevels=1,
            .Format=DXGI_FORMAT_R8G8B8A8_UNORM,.SampleDesc={1,0},.Layout=(D3D12_TEXTURE_LAYOUT)256};
        CHECK(SUCCEEDED(retail_address_texture(&d,(uintptr_t)guest_memory[4],&pshape,D3D12_RESOURCE_STATE_COPY_SOURCE,NULL,&IID_ID3D12Resource,(void **)&external_present)));
    }
    Resource staging[3]={0};
    Resource *msaa_src=NULL;void *msaa_range=NULL;Heap *rtv=NULL;
    Resource *depth_src=NULL;void *depth_range=NULL;Heap *dsv=NULL;
    if(depth||depth_draw){
        D3D12_RESOURCE_DESC ds={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Alignment=65536,.Width=4,.Height=2,.DepthOrArraySize=1,.MipLevels=1,
            .Format=DXGI_FORMAT_D32_FLOAT_S8X24_UINT,.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN,.Flags=D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL};
        uint64_t size,alignment;
        CHECK(SUCCEEDED(retail_msaa_requirements(&d,&ds,&size,&alignment))&&alignment==65536&&size<=4194304);
        depth_range=VirtualAlloc(NULL,(SIZE_T)size,MEM_RESERVE,PAGE_NOACCESS);CHECK(depth_range);
        CHECK(SUCCEEDED(retail_address_attachment(&d,(uintptr_t)depth_range,&ds,D3D12_RESOURCE_STATE_DEPTH_WRITE,NULL,&IID_ID3D12Resource,(void **)&depth_src)));
        D3D12_DESCRIPTOR_HEAP_DESC hd={.Type=D3D12_DESCRIPTOR_HEAP_TYPE_DSV,.NumDescriptors=1};
        CHECK(SUCCEEDED(create_heap(&d,&hd,&IID_ID3D12DescriptorHeap,(void **)&dsv)));
        create_dsv(&d,depth_src,NULL,(D3D12_CPU_DESCRIPTOR_HANDLE){.ptr=dsv->base});
    }
    if(msaa){
        D3D12_RESOURCE_DESC color={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Alignment=65536,.Width=4,.Height=2,.DepthOrArraySize=1,.MipLevels=1,
            .Format=DXGI_FORMAT_R8G8B8A8_UNORM,.SampleDesc={4,0},.Layout=D3D12_TEXTURE_LAYOUT_UNKNOWN,.Flags=D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
        uint64_t size,alignment;
        CHECK(SUCCEEDED(retail_msaa_requirements(&d,&color,&size,&alignment))&&alignment==65536&&size<=4194304);
        msaa_range=VirtualAlloc(NULL,(SIZE_T)size,MEM_RESERVE,PAGE_NOACCESS);CHECK(msaa_range);
        CHECK(SUCCEEDED(retail_address_attachment(&d,(uintptr_t)msaa_range,&color,D3D12_RESOURCE_STATE_RENDER_TARGET,NULL,&IID_ID3D12Resource,(void **)&msaa_src)));
        CHECK(SUCCEEDED(mixed_color_attachment(&d,msaa_src)));
        // A CPU-committed page would invalidate the native-owned profile.
        CHECK(VirtualAlloc(msaa_range,4096,MEM_COMMIT,PAGE_READWRITE)==msaa_range);
        CHECK(FAILED(mixed_color_attachment(&d,msaa_src)));
        CHECK(VirtualFree(msaa_range,4096,MEM_DECOMMIT));
        CHECK(SUCCEEDED(mixed_color_attachment(&d,msaa_src)));
        D3D12_DESCRIPTOR_HEAP_DESC hd={.Type=D3D12_DESCRIPTOR_HEAP_TYPE_RTV,.NumDescriptors=1};
        CHECK(SUCCEEDED(create_heap(&d,&hd,&IID_ID3D12DescriptorHeap,(void **)&rtv)));
        create_rtv(&d,msaa_src,NULL,(D3D12_CPU_DESCRIPTOR_HANDLE){.ptr=rtv->base});
        wh_put32(b,4);wh_put32(b+4,2);wh_put32(b+8,28);wh_put32(b+12,1);CALL(20,b,16,reply,8);
        target.obj=(Obj){.refs=1,.kind=RES,.parent=&d};target.id=wh_get64(reply);
        target.desc=color;target.desc.Alignment=0;target.desc.SampleDesc.Count=1;
        target.state=D3D12_RESOURCE_STATE_RESOLVE_DEST;
    }
    if(raster){
        f=fopen("raster-request.bin","rb");CHECK(f);
        n=fread(b,1,sizeof(b),f);CHECK(!ferror(f)&&feof(f));fclose(f);
        CHECK(n>20&&n==20+(size_t)wh_get32(b+8)+wh_get32(b+12)+wh_get32(b+16));
        raster_root=calloc(1,sizeof(*raster_root)+wh_get32(b+8));CHECK(raster_root);
        raster_root->obj=(Obj){.refs=1,.kind=ROOT,.parent=&d};raster_root->len=wh_get32(b+8);
        memcpy(raster_root->bytes,b+20,raster_root->len);
        CALL(67,b,n,reply,8);
        raster_pipeline.obj=(Obj){.refs=1,.kind=PIPELINE,.parent=&d};
        raster_pipeline.id=wh_get64(reply);raster_pipeline.root=raster_root;
        raster_pipeline.retail_raster=1;raster_pipeline.format=DXGI_FORMAT_R8G8B8A8_UNORM;
        if(depth_draw)raster_pipeline.depth_format=DXGI_FORMAT_D32_FLOAT_S8X24_UINT;
        wh_put32(b,4);wh_put32(b+4,2);wh_put32(b+8,28);wh_put32(b+12,1);CALL(20,b,16,reply,8);
        target.obj=(Obj){.refs=1,.kind=RES,.parent=&d};target.id=wh_get64(reply);
        target.desc=(D3D12_RESOURCE_DESC){.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=4,.Height=2,.DepthOrArraySize=1,.MipLevels=1,
            .Format=DXGI_FORMAT_R8G8B8A8_UNORM,.SampleDesc={1,0},.Flags=D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
        target.state=D3D12_RESOURCE_STATE_RENDER_TARGET;
    }
    D3D12_TEXTURE_COPY_LOCATION footprint={0},sub={0};
    if(mixed){
        for(unsigned i=0;i<3;i++){
            wh_put64(b,1024);CALL(i==1?29:10,b,8,reply,8);
            staging[i].obj=(Obj){.refs=1,.kind=RES,.parent=&d};staging[i].id=wh_get64(reply);
            staging[i].desc=shape;staging[i].placed=i==1;
            staging[i].heap.Type=i==1?D3D12_HEAP_TYPE_DEFAULT:i==2?D3D12_HEAP_TYPE_READBACK:D3D12_HEAP_TYPE_UPLOAD;
        }
        // Native staging -> partial external texture upload -> typed
        // dispatch -> external texture download -> native buffer copy.
        // Transition through legal compute-queue states and restore them
        // so a second execution of this recorded list is valid.
        D3D12_RESOURCE_BARRIER tr={.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION};
        tr.Transition.pResource=(ID3D12Resource *)images[0];
        tr.Transition.Subresource=D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
        tr.Transition.StateBefore=D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
        tr.Transition.StateAfter=D3D12_RESOURCE_STATE_COPY_DEST;transition(&list,1,&tr);
        footprint.pResource=(ID3D12Resource *)&staging[0];footprint.Type=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT;
        footprint.PlacedFootprint.Footprint=(D3D12_SUBRESOURCE_FOOTPRINT){DXGI_FORMAT_R32G32B32A32_FLOAT,8,1,1,256};
        sub.pResource=(ID3D12Resource *)images[0];sub.Type=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
        D3D12_BOX box={0,0,0,4,1,1};
        copy_texture(&list,&sub,0,0,0,&footprint,&box);
        tr.Transition.StateBefore=D3D12_RESOURCE_STATE_COPY_DEST;tr.Transition.StateAfter=D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
        transition(&list,1,&tr);
        CHECK(SUCCEEDED(list.error)&&list.image_count==3);
    }
    if(external_buffer)copy_buffer(&list,cb,256,external,128,32);
    dispatch_compute(&list,4,1,1);CHECK(SUCCEEDED(list.error)&&list.dispatch_count==1);
    if(mixed){
        retail_cache_barrier(&list,0,0,0,0);
        D3D12_RESOURCE_BARRIER tr={.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION};
        tr.Transition.pResource=(ID3D12Resource *)images[1];tr.Transition.Subresource=D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
        tr.Transition.StateBefore=D3D12_RESOURCE_STATE_UNORDERED_ACCESS;tr.Transition.StateAfter=D3D12_RESOURCE_STATE_COPY_SOURCE;
        transition(&list,1,&tr);
        sub.pResource=(ID3D12Resource *)images[1];footprint.pResource=(ID3D12Resource *)&staging[1];
        copy_texture(&list,&footprint,0,0,0,&sub,NULL);
        tr.Transition.StateBefore=D3D12_RESOURCE_STATE_COPY_SOURCE;tr.Transition.StateAfter=D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        transition(&list,1,&tr);
        if(external_buffer){
            copy_buffer(&list,external,512,&staging[1],0,128);
            copy_buffer(&list,&staging[2],512,external,512,128);
        }else copy_buffer(&list,&staging[2],512,&staging[1],0,128);
        CHECK(SUCCEEDED(list.error)&&list.image_count==6&&list.count==(external_buffer?3u:1u)&&list.barrier_count==1);
    }
    if(raster){
        bind_pipeline(&list,&raster_pipeline);bind_root(&list,raster_root);
        // Synthetic package has a public root hash, not the retail title's
        // hard-coded root identity. Install the already retained root SRV
        // exactly as the production bind method would; do not weaken that
        // method's title hash gate just for this execution control.
        list.graphics_srv=cb;addref(&cb->obj);list.graphics_srv_offset=256;
        if(depth_draw){
            D3D12_DESCRIPTOR_HEAP_DESC hd={.Type=D3D12_DESCRIPTOR_HEAP_TYPE_RTV,.NumDescriptors=1};
            CHECK(SUCCEEDED(create_heap(&d,&hd,&IID_ID3D12DescriptorHeap,(void **)&rtv)));
            D3D12_CPU_DESCRIPTOR_HANDLE color_handle={.ptr=rtv->base},depth_handle={.ptr=dsv->base};
            create_rtv(&d,&target,NULL,color_handle);
            FLOAT blue[]={0,0,1,1};clear_rtv(&list,color_handle,blue,0,NULL);
            clear_dsv(&list,depth_handle,(D3D12_CLEAR_FLAGS)3,0.5f,71,0,NULL);
            targets(&list,1,&color_handle,FALSE,&depth_handle);
            CHECK(SUCCEEDED(list.error)&&list.image_count==8&&list.depth_target==depth_src);
        }else{list.target=&target;addref(&target.obj);}
        list.topology=4;list.has_viewport=1;list.has_scissor=1;
        list.viewport=(D3D12_VIEWPORT){0,0,4,2,0,1};list.scissor=(RECT){0,0,4,2};
        draw(&list,3,1,0,0);CHECK(SUCCEEDED(list.error)&&list.image_count==(depth_draw?9u:7u));
        ImageOp *draw_op=&list.images[depth_draw?8:6];CHECK(SUCCEEDED(mixed_image_preflight(&d,draw_op)));
        uint64_t saved=draw_op->words[4];draw_op->words[4]=1024;
        CHECK(FAILED(mixed_image_preflight(&d,draw_op)));draw_op->words[4]=saved;
        if(depth_draw){
            ImageOp invalid=*draw_op;invalid.words[1]^=UINT64_C(1)<<32;CHECK(FAILED(mixed_image_preflight(&d,&invalid)));
            draw(&list,3,1,3,0);CHECK(SUCCEEDED(list.error)&&list.image_count==10);
        }
        D3D12_RESOURCE_BARRIER tr={.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION};
        tr.Transition.pResource=(ID3D12Resource *)&target;tr.Transition.Subresource=D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
        tr.Transition.StateBefore=D3D12_RESOURCE_STATE_RENDER_TARGET;tr.Transition.StateAfter=D3D12_RESOURCE_STATE_COPY_SOURCE;
        transition(&list,1,&tr);
        sub.pResource=(ID3D12Resource *)&target;footprint.pResource=(ID3D12Resource *)&staging[2];
        footprint.PlacedFootprint.Footprint=(D3D12_SUBRESOURCE_FOOTPRINT){DXGI_FORMAT_R8G8B8A8_UNORM,4,2,1,256};
        copy_texture(&list,&footprint,0,0,0,&sub,NULL);
        tr.Transition.StateBefore=D3D12_RESOURCE_STATE_COPY_SOURCE;tr.Transition.StateAfter=D3D12_RESOURCE_STATE_RENDER_TARGET;
        transition(&list,1,&tr);
        CHECK(SUCCEEDED(list.error)&&list.image_count==(depth_draw?13u:10u));
    }
    if(depth){
        clear_dsv(&list,(D3D12_CPU_DESCRIPTOR_HANDLE){.ptr=dsv->base},(D3D12_CLEAR_FLAGS)3,0.25f,71,0,NULL);
        CHECK(SUCCEEDED(list.error)&&list.image_count==7);
        ImageOp invalid=list.images[6];CHECK(SUCCEEDED(mixed_image_preflight(&d,&invalid)));
        invalid.words[2]=1;CHECK(FAILED(mixed_image_preflight(&d,&invalid)));
        invalid=list.images[6];invalid.words[3]=0x7fc00000;CHECK(FAILED(mixed_image_preflight(&d,&invalid)));
        invalid=list.images[6];invalid.words[4]=256;CHECK(FAILED(mixed_image_preflight(&d,&invalid)));
        CHECK(VirtualAlloc(depth_range,4096,MEM_COMMIT,PAGE_READWRITE)==depth_range);
        CHECK(FAILED(mixed_image_preflight(&d,&list.images[6])));
        CHECK(VirtualFree(depth_range,4096,MEM_DECOMMIT));
        D3D12_RESOURCE_BARRIER tr={.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION};
        tr.Transition.pResource=(ID3D12Resource *)depth_src;tr.Transition.Subresource=D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
        tr.Transition.StateBefore=D3D12_RESOURCE_STATE_DEPTH_WRITE;tr.Transition.StateAfter=D3D12_RESOURCE_STATE_DEPTH_READ;
        transition(&list,1,&tr);
        tr.Transition.StateBefore=D3D12_RESOURCE_STATE_DEPTH_READ;tr.Transition.StateAfter=D3D12_RESOURCE_STATE_DEPTH_WRITE;
        transition(&list,1,&tr);CHECK(SUCCEEDED(list.error)&&list.image_count==9);
    }
    if(msaa){
        FLOAT color[]={0,1,1,1};
        clear_rtv(&list,(D3D12_CPU_DESCRIPTOR_HANDLE){.ptr=rtv->base},color,0,NULL);
        D3D12_RESOURCE_BARRIER tr={.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION};
        tr.Transition.pResource=(ID3D12Resource *)msaa_src;tr.Transition.Subresource=D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
        tr.Transition.StateBefore=D3D12_RESOURCE_STATE_RENDER_TARGET;tr.Transition.StateAfter=D3D12_RESOURCE_STATE_RESOLVE_SOURCE;
        transition(&list,1,&tr);
        resolve_subresource(&list,&target,0,msaa_src,0,DXGI_FORMAT_R8G8B8A8_UNORM);
        CHECK(SUCCEEDED(list.error)&&list.image_count==9);
        CHECK(SUCCEEDED(mixed_image_preflight(&d,&list.images[8])));
        ImageOp invalid=list.images[8];invalid.words[3]=1;CHECK(FAILED(mixed_image_preflight(&d,&invalid)));
        invalid=list.images[8];invalid.buffer=&target;CHECK(FAILED(mixed_image_preflight(&d,&invalid)));
        tr.Transition.StateBefore=D3D12_RESOURCE_STATE_RESOLVE_SOURCE;tr.Transition.StateAfter=D3D12_RESOURCE_STATE_RENDER_TARGET;
        transition(&list,1,&tr);
        tr.Transition.pResource=(ID3D12Resource *)&target;
        tr.Transition.StateBefore=D3D12_RESOURCE_STATE_RESOLVE_DEST;tr.Transition.StateAfter=D3D12_RESOURCE_STATE_COPY_SOURCE;
        transition(&list,1,&tr);
        sub.pResource=(ID3D12Resource *)&target;footprint.pResource=(ID3D12Resource *)&staging[2];
        footprint.PlacedFootprint.Offset=0;
        footprint.PlacedFootprint.Footprint=(D3D12_SUBRESOURCE_FOOTPRINT){DXGI_FORMAT_R8G8B8A8_UNORM,4,2,1,256};
        copy_texture(&list,&footprint,0,0,0,&sub,NULL);
        tr.Transition.StateBefore=D3D12_RESOURCE_STATE_COPY_SOURCE;tr.Transition.StateAfter=D3D12_RESOURCE_STATE_RESOLVE_DEST;
        transition(&list,1,&tr);CHECK(SUCCEEDED(list.error)&&list.image_count==13);
    }
    if(raw)CHECK(!memcmp(records+16,raw_words,32)&&images[0]->typed_registered);
    list.phase=CLOSED;
    TypedSnapshot *t=list.dispatches[0].typed;
    CHECK(SUCCEEDED(typed_texture_preflight(t)));
    if(xmem){
        CHECK(page_stat(0,0)==page_stat(1,0));
        CHECK(map_page((uintptr_t)guest_memory[1],(uintptr_t)memory[0]));
        CHECK(FAILED(typed_texture_preflight(t)));
        CHECK(page_stat(0,0)==page_stat(1,0));
        CHECK(map_page((uintptr_t)guest_memory[1],(uintptr_t)memory[1]));
        CHECK(SUCCEEDED(typed_texture_preflight(t)));
    }
    TypedSnapshot duplicate=*t;duplicate.owners[2]=duplicate.owners[0];CHECK(FAILED(typed_texture_preflight(&duplicate)));
    DWORD old;CHECK(VirtualProtect(memory[1],4096,PAGE_NOACCESS,&old));
    CHECK(FAILED(typed_texture_preflight(t)));CHECK(VirtualProtect(memory[1],4096,old,&old));
    Queue q={0};q.obj.parent=&d;q.type=alloc.type;List *submitted[]={&list};
    RetailQueue retail_q={0};retail_q.core=&q;
    if(present){
        Resource *src[]={&target};PresentPlane plane={.token=99,.resource_count=1,.resources=src};
        CHECK(FAILED(retail_present(&retail_q,1,&plane,NULL))); // wrong state
        src[0]=external_present;
        DWORD protection;CHECK(VirtualProtect(memory[4],4096,PAGE_NOACCESS,&protection));
        CHECK(FAILED(retail_present(&retail_q,1,&plane,NULL)));
        CHECK(VirtualProtect(memory[4],4096,protection,&protection));
    }
    for(unsigned pass=0;pass<2;pass++){
        if(xmem&&pass){
            CHECK(page_stat(0,0)==page_stat(1,0));
            for(unsigned i=0;i<memories;i++){
                retired[i]=memory[i];
                memory[i]=VirtualAlloc(NULL,65536,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);CHECK(memory[i]);
                memcpy(memory[i],retired[i],4096);
                CHECK(map_page((uintptr_t)guest_memory[i],(uintptr_t)memory[i]));
                DWORD previous;
                CHECK(VirtualProtect(retired[i],65536,PAGE_NOACCESS,&previous));
                if(i==3)CHECK(VirtualProtect(memory[i]+4096,4096,PAGE_NOACCESS,&previous));
            }
        }
        float input[32],initial[32],output[32],params[8];float mul=pass?3.0f:2.0f,add=pass?7.0f:1.0f;
        for(unsigned j=0;j<32;j++){input[j]=(float)j+(float)pass*100;initial[j]=(float)j-200-(float)pass*100;}
        for(unsigned j=0;j<4;j++){params[j]=mul;params[j+4]=add;}
        if(tiled){
            // A 1x1 RGBA32F texel is at offset zero of each independently
            // allocated 4 KiB slice. Distinct layer values catch view-base
            // and layer-selection mistakes without round-tripping the DUT.
            for(unsigned layer=0;layer<(array?3u:1u);layer++){
                float pixel[4];for(unsigned c=0;c<4;c++)pixel[c]=100.0f*(float)pass+20.0f*(float)layer+(float)c;
                memcpy(memory[0]+4096*layer,pixel,sizeof(pixel));
            }
        }else if(mixed){
            float seed[32];for(unsigned j=0;j<32;j++)seed[j]=input[j]+1000;
            memcpy(memory[0],seed,sizeof(seed));
            wh_put64(b,staging[0].id);wh_put64(b+8,0);memcpy(b+16,input,sizeof(input));CALL(11,b,16+sizeof(input),NULL,0);
        }else memcpy(memory[0],input,sizeof(input));
        memcpy(memory[1],initial,sizeof(initial));
        if(external_buffer){
            memset(memory[3],0x6d,4096);memcpy(memory[3]+128,params,sizeof(params));
            memset(memory[2],0x7b,1024); // Incorrect stale CBV unless copy is published first.
        }else memcpy(memory[2]+256,params,sizeof(params));
        if(mixed)execute_now(&q,1,submitted);else execute_ordered(&q,1,submitted);
        memcpy(output,memory[1],sizeof(output));
        for(unsigned j=0;j<32;j++){
            float v=tiled?100.0f*(float)pass+20.0f*(float)(array?1+(j/4)%2:0)+(float)(j%4):input[j];
            CHECK(output[j]==(j<16?v*mul+add:initial[j]));
        }
        if(tiled){
            for(unsigned layer=0;layer<(array?3u:1u);layer++){
                float pixel[4];memcpy(pixel,memory[0]+4096*layer,sizeof(pixel));
                for(unsigned c=0;c<4;c++)CHECK(pixel[c]==100.0f*(float)pass+20.0f*(float)layer+(float)c);
                for(unsigned j=16;j<4096;j++)CHECK(memory[0][4096*layer+j]==0xa5);
            }
        }else{
            if(mixed){
                float source[32],copied[32];memcpy(source,memory[0],sizeof(source));
                for(unsigned j=0;j<32;j++)CHECK(source[j]==input[j]+(j<16?0:1000));
                wh_put64(b,staging[2].id);wh_put64(b+8,512);wh_put32(b+16,sizeof(copied));CALL(12,b,20,copied,sizeof(copied));
                CHECK(!memcmp(copied,output,sizeof(copied)));
                if(external_buffer){
                    CHECK(!memcmp(memory[2]+256,params,sizeof(params)));
                    CHECK(!memcmp(memory[3]+512,output,sizeof(output)));
                    CHECK(!memcmp(memory[3]+128,params,sizeof(params)));
                    for(unsigned k=0;k<1024;k++)if(k<256||k>=288)CHECK(memory[2][k]==0x7b);
                    for(unsigned k=0;k<4096;k++)if((k<128||k>=160)&&(k<512||k>=640))CHECK(memory[3][k]==0x6d);
                }
            }else CHECK(!memcmp(memory[0],input,sizeof(input)));
            for(uint64_t j=128;j<extent[0];j++)CHECK(memory[0][j]==0xa5);
        }
        for(uint64_t j=128;j<extent[1];j++)CHECK(memory[1][j]==0x5a);
        if(msaa){
            uint8_t rgba[16];for(unsigned y=0;y<2;y++){
                wh_put64(b,staging[2].id);wh_put64(b+8,y*256);wh_put32(b+16,sizeof(rgba));CALL(12,b,20,rgba,sizeof(rgba));
                for(unsigned x=0;x<4;x++)CHECK(rgba[4*x]==0&&rgba[4*x+1]==255&&rgba[4*x+2]==255&&rgba[4*x+3]==255);
            }
        }
        if(raster){
            uint8_t rgba[16];for(unsigned y=0;y<2;y++){
                wh_put64(b,staging[2].id);wh_put64(b+8,y*256);wh_put32(b+16,sizeof(rgba));CALL(12,b,20,rgba,sizeof(rgba));
                for(unsigned x=0;x<4;x++){
                    unsigned green=depth_draw&&depth_profile!=1&&depth_profile!=3?255:pass?255:0;
                    CHECK(rgba[4*x]==(depth_draw?255:pass?0:255)&&rgba[4*x+1]==green&&rgba[4*x+2]==0&&rgba[4*x+3]==255);
                }
            }
            if(present){
                // Record and execute the real presentation transition.
                List p={0};p.obj=(Obj){.vt=retail_list6_vt,.refs=1,.kind=LIST,.parent=&d};p.phase=OPEN;p.allocator=&alloc;
                D3D12_RESOURCE_BARRIER tr={.Type=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION};
                tr.Transition.pResource=(ID3D12Resource *)&target;tr.Transition.Subresource=D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
                tr.Transition.StateBefore=D3D12_RESOURCE_STATE_RENDER_TARGET;tr.Transition.StateAfter=D3D12_RESOURCE_STATE_COPY_SOURCE;
                transition(&p,1,&tr);CHECK(SUCCEEDED(close_list(&p)));List *p_lists[]={&p};execute_now(&q,1,p_lists);
                Resource *src[]={&target};PresentPlane plane={.token=100+2*pass,.resource_count=1,.resources=src};
                CHECK(SUCCEEDED(retail_present(&retail_q,1,&plane,NULL)));
                clear_list(&p);p.phase=OPEN;
                tr.Transition.StateBefore=D3D12_RESOURCE_STATE_COPY_SOURCE;tr.Transition.StateAfter=D3D12_RESOURCE_STATE_RENDER_TARGET;
                transition(&p,1,&tr);CHECK(SUCCEEDED(close_list(&p)));execute_now(&q,1,p_lists);clear_list(&p);
                // The next frame comes from fresh CPU linear backing,
                // using a distinguishable pixel pattern and the same WSI.
                for(unsigned y=0;y<2;y++)for(unsigned x=0;x<4;x++){
                    uint8_t pixel[4]={0,0,(uint8_t)(pass?127:255),255};
                    memcpy(memory[4]+y*256+x*4,pixel,4);
                }
                src[0]=external_present;plane.token++;
                CHECK(SUCCEEDED(retail_present(&retail_q,1,&plane,NULL)));
                // Verify native shadow bytes, independent of successful WSI.
                uint64_t row[]={2,external_present->id,staging[2].id,0,256,0};
                for(unsigned k=0;k<6;k++)wh_put64(b+k*8,row[k]);CALL(21,b,48,NULL,0);
                for(unsigned y=0;y<2;y++){
                    wh_put64(b,staging[2].id);wh_put64(b+8,y*256);wh_put32(b+16,sizeof(rgba));CALL(12,b,20,rgba,sizeof(rgba));
                    for(unsigned x=0;x<4;x++)CHECK(rgba[x*4]==0&&rgba[x*4+1]==0&&rgba[x*4+2]==(pass?127:255)&&rgba[x*4+3]==255);
                }
            }
        }
    }
    clear_list(&list);free(list.dispatches);
    if(mixed)for(unsigned i=0;i<3;i++){CHECK(staging[i].obj.refs==1);wh_put64(b,staging[i].id);CALL(i==1?28:15,b,8,NULL,0);}
    if(depth||depth_draw){
        release(&dsv->obj);CHECK(depth_src->obj.refs==1);release(&depth_src->obj);
        CHECK(VirtualFree(depth_range,0,MEM_RELEASE));
    }
    if(msaa){
        CHECK(target.obj.refs==1);wh_put64(b,target.id);CALL(22,b,8,NULL,0);
        release(&rtv->obj);CHECK(msaa_src->obj.refs==1);release(&msaa_src->obj);
        CHECK(VirtualFree(msaa_range,0,MEM_RELEASE));
    }
    if(raster){
        if(depth_draw)release(&rtv->obj);
        CHECK(target.obj.refs==1&&raster_pipeline.obj.refs==1&&raster_root->obj.refs==1);
        wh_put64(b,target.id);CALL(22,b,8,NULL,0);
        wh_put64(b,raster_pipeline.id);CALL(24,b,8,NULL,0);free(raster_root);
    }
    CHECK(images[0]->obj.refs==1&&images[1]->obj.refs==1&&cb->obj.refs==1);
    release(&images[0]->obj);release(&images[1]->obj);release(&cb->obj);
    if(external_buffer){CHECK(external->obj.refs==1);release(&external->obj);}
    if(present){CHECK(external_present->obj.refs==1);release(&external_present->obj);}
    if(xmem){
        CHECK(page_stat(0,0)>0&&page_stat(0,0)==page_stat(1,0)&&!page_stat(2,0));
        const uint64_t expected[4]={2*extent[0],2*extent[1],64,256};
        for(unsigned i=0;i<4;i++){
            CHECK(page_stat(3,(uintptr_t)guest_memory[i])==2);
            CHECK(page_stat(4,(uintptr_t)guest_memory[i])==expected[i]);
        }
    }
    for(unsigned i=0;i<memories;i++){
        CHECK(VirtualFree(memory[i],0,MEM_RELEASE));
        if(xmem){CHECK(VirtualFree(guest_memory[i],0,MEM_RELEASE));CHECK(VirtualFree(retired[i],0,MEM_RELEASE));}
    }
    if(xmem){CHECK(FreeLibrary(xmodule));puts("V07 TYPED_XMEM_E2E PASS nonidentity=1 remap=1 aliases_rejected=1 leases_balanced=1 writes=8");}
    wh_put64(b,pipeline.id);CALL(37,b,8,NULL,0);
    CHECK(!d.typed_resources&&!d.addressed_buffers&&!d.addressed_attachments);
    CALL(2,NULL,0,NULL,0);wh_rpc_disconnect(&d.rpc);free(root);
    if(depth)puts("V07 MIXED_DEPTH_E2E PASS clears=2 rejected=4 aspects=depth,stencil");
    if(msaa)puts("V07 MIXED_MSAA_E2E PASS samples=4 bytes=64 resolves=2 rejected=3");
    if(present)puts("V07 MIXED_PRESENT_E2E PASS native=2 external=2 bytes=128 rejected=2");
    if(depth_profile==1)puts("V07 MIXED_DEPTH_DRAW_E2E PASS bytes=64 draws=4 submissions=2 depth_write=1 less_rejection=1");
    else if(depth_draw)printf("V07 MIXED_DEPTH_PROFILE_E2E PASS profile=%u bytes=64 draws=4 submissions=2\n",depth_profile);
    else if(raster)puts("V07 MIXED_RASTER_E2E PASS bytes=64 draws=2 submissions=2 invalid_range_rejected=1");
    else if(external_buffer)puts("V07 MIXED_BUFFER_E2E PASS bytes=256 submissions=2 buffer_copies=3 rejected=4 guard_page=1");
    else if(mixed)puts("V07 MIXED_EXTERNAL_E2E PASS bytes=256 submissions=2 transitions=4 image_copies=2 buffer_copies=1 barrier=1");
    if(tiled)printf("V07 RAW_TILED_SRV_E2E PASS shape=%s bytes=256 alias_rejected=1 layer_range=%s\n",array?"array":"plane",array?"1:2":"0:1");
    else if(raw)printf("V07 RAW_LINEAR_SRV_E2E PASS dimension=%s bytes=256 copied=1 malformed_rejected=1 unowned_rejected=1\n",plane?"2D":"1D");
    puts("V07 TYPED_TEXTURE_E2E PASS bytes=256 dispatches=2 partial_write=1 padding=1 rejected=2");return 0;
}
