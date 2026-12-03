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
    const int external_buffer=mode&&!strcmp(mode,"mixed-buffer");
    const int mixed=external_buffer||(mode&&!strcmp(mode,"mixed"));
    if(mixed)CHECK(!_putenv("WORMHOLE_NATIVE_RETAIL_TYPED_MIXED=1"));
    const int tiled=mode&&(!strcmp(mode,"tiled-plane")||!strcmp(mode,"tiled-array"));
    const int array=tiled&&!strcmp(mode,"tiled-array");
    const int raw=tiled||(mode&&(!strcmp(mode,"raw-line")||!strcmp(mode,"raw-plane")));
    const int plane=tiled||(raw&&!strcmp(mode,"raw-plane"));
    BYTE *memory[4]={0};Resource *images[2]={0};
    for(unsigned i=0;i<(external_buffer?4u:3u);i++){memory[i]=VirtualAlloc(NULL,65536,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);CHECK(memory[i]);}
    uint64_t extent[2],align;
    for(unsigned i=0;i<2;i++){
        D3D12_RESOURCE_DESC shape={.Dimension=(!i&&plane)?D3D12_RESOURCE_DIMENSION_TEXTURE2D:D3D12_RESOURCE_DIMENSION_TEXTURE1D,
            .Width=(!i&&tiled)?1:8,.Height=(!i&&plane&&!tiled)?2:1,.DepthOrArraySize=(!i&&array)?3:1,.MipLevels=1,
            .Format=DXGI_FORMAT_R32G32B32A32_FLOAT,.SampleDesc={1,0},.Layout=(D3D12_TEXTURE_LAYOUT)((!i&&tiled)?261:256),
            .Flags=i?D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS:(!i&&tiled)?(D3D12_RESOURCE_FLAGS)0x00300000u:0};
        CHECK(SUCCEEDED(retail_xg_requirements(&d,&shape,&extent[i],&align)));
        CHECK(extent[i]>128&&extent[i]<=65536&&align==((!i&&tiled)?4096:256));
        if(!i&&tiled)CHECK(extent[i]==(array?12288:4096));
        CHECK(SUCCEEDED(retail_address_texture(&d,(uintptr_t)memory[i],&shape,
            i?D3D12_RESOURCE_STATE_UNORDERED_ACCESS:D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,NULL,&IID_ID3D12Resource,(void **)&images[i])));
        memset(memory[i],i?0x5a:0xa5,(size_t)extent[i]);
    }
    D3D12_RESOURCE_DESC shape={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=1024,.Height=1,.DepthOrArraySize=1,.MipLevels=1,
        .SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    Resource *cb=NULL;
    CHECK(SUCCEEDED(retail_address_buffer(&d,(uintptr_t)memory[2],&shape,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,(void **)&cb)));
    Resource *external=NULL;
    if(external_buffer){
        D3D12_RESOURCE_DESC ext_shape=shape;ext_shape.Width=8192;
        CHECK(SUCCEEDED(retail_address_buffer(&d,(uintptr_t)memory[3],&ext_shape,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,(void **)&external)));
        DWORD protection;CHECK(VirtualProtect(memory[3]+4096,4096,PAGE_NOACCESS,&protection));
        // Rejected preflights must not upload, copy, or modify either shadow.
        Copy bad={external,external,128,144,32};CHECK(FAILED(mixed_copy_preflight(&bad)));
        bad=(Copy){external,cb,4096,256,32};CHECK(FAILED(mixed_copy_preflight(&bad)));
        bad=(Copy){cb,external,256,4096,32};CHECK(FAILED(mixed_copy_preflight(&bad)));
        bad=(Copy){external,cb,128,256,32};CHECK(SUCCEEDED(mixed_copy_preflight(&bad)));
        Resource *alias=NULL;ext_shape.Width=32;
        CHECK(SUCCEEDED(retail_address_buffer(&d,(uintptr_t)memory[3]+144,&ext_shape,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,(void **)&alias)));
        bad=(Copy){external,alias,128,0,32};CHECK(FAILED(mixed_copy_preflight(&bad)));
        release(&alias->obj);
    }
    uint32_t records[32]={0};Heap heap={0};heap.obj=(Obj){.refs=1,.kind=HEAP,.parent=&d};
    heap.base=(uintptr_t)records;heap.desc.Type=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
    heap.desc.Flags=D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE;heap.desc.NumDescriptors=4;
    heap.free_arena=(DescriptorFree)(uintptr_t)1;d.heaps=&heap;
    uint32_t raw_words[8]={0};
    if(raw){
        XboxAddressSrv view={0};view.address=(uintptr_t)memory[0];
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
    D3D12_CONSTANT_BUFFER_VIEW_DESC desc={.BufferLocation=(uintptr_t)memory[2]+256,.SizeInBytes=32};
    retail_cbv(&d,&desc,(D3D12_CPU_DESCRIPTOR_HANDLE){.ptr=heap.base+96});
    CHECK((raw||images[0]->typed_registered)&&images[1]->typed_registered&&cb->typed_registered);
    Allocator alloc={0};alloc.obj=(Obj){.refs=1,.kind=ALLOC,.parent=&d};alloc.type=D3D12_COMMAND_LIST_TYPE_COMPUTE;
    List list={0};list.obj=(Obj){.vt=retail_list6_vt,.refs=1,.kind=LIST,.parent=&d};list.phase=OPEN;list.allocator=&alloc;
    bind_compute_root(&list,root);bind_pipeline(&list,&pipeline);
    Heap *heaps[]={&heap};bind_descriptor_heaps(&list,1,heaps);
    bind_compute_table(&list,0,(D3D12_GPU_DESCRIPTOR_HANDLE){.ptr=heap.base});
    if(raw){
        TypedSnapshot *invalid=NULL;
        records[18]^=1;CHECK(FAILED(capture_typed_guest(&list,&invalid))&&!invalid);records[18]^=1;
        if(tiled){
            CHECK(!retail_xg_srv_words(&images[0]->desc,(uintptr_t)memory[2],D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,array?13:9,array?1:0,array?2:1,records+16));
        }else CHECK(typed_linear_address_words(&images[0]->desc,(uintptr_t)memory[2],records+16));
        CHECK(FAILED(capture_typed_guest(&list,&invalid))&&!invalid);
        if(tiled){
            memcpy(records+16,raw_words,32);
            // Same virtual range with a second resource is ambiguous even
            // when only one exact raw descriptor encoding matches it.
            Resource *alias=NULL;D3D12_RESOURCE_DESC alias_shape=images[0]->desc;alias_shape.Width=2;
            CHECK(SUCCEEDED(retail_address_texture(&d,(uintptr_t)memory[0],&alias_shape,D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,NULL,&IID_ID3D12Resource,(void **)&alias)));
            CHECK(FAILED(capture_typed_guest(&list,&invalid))&&!invalid);
            release(&alias->obj);
            if(array){
                records[20]=(2u<<16)|3u;CHECK(FAILED(capture_typed_guest(&list,&invalid))&&!invalid);
            }
        }
        memcpy(records+16,raw_words,32);
        CHECK(images[0]->obj.refs==1);
    }
    Resource staging[3]={0};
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
    if(raw)CHECK(!memcmp(records+16,raw_words,32)&&images[0]->typed_registered);
    list.phase=CLOSED;
    TypedSnapshot *t=list.dispatches[0].typed;
    CHECK(SUCCEEDED(typed_texture_preflight(t)));
    TypedSnapshot duplicate=*t;duplicate.owners[2]=duplicate.owners[0];CHECK(FAILED(typed_texture_preflight(&duplicate)));
    DWORD old;CHECK(VirtualProtect(memory[1],4096,PAGE_NOACCESS,&old));
    CHECK(FAILED(typed_texture_preflight(t)));CHECK(VirtualProtect(memory[1],4096,old,&old));
    Queue q={0};q.obj.parent=&d;q.type=D3D12_COMMAND_LIST_TYPE_COMPUTE;List *submitted[]={&list};
    for(unsigned pass=0;pass<2;pass++){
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
    }
    clear_list(&list);free(list.dispatches);
    if(mixed)for(unsigned i=0;i<3;i++){CHECK(staging[i].obj.refs==1);wh_put64(b,staging[i].id);CALL(i==1?28:15,b,8,NULL,0);}
    CHECK(images[0]->obj.refs==1&&images[1]->obj.refs==1&&cb->obj.refs==1);
    release(&images[0]->obj);release(&images[1]->obj);release(&cb->obj);
    if(external_buffer){CHECK(external->obj.refs==1);release(&external->obj);}
    for(unsigned i=0;i<(external_buffer?4u:3u);i++)CHECK(VirtualFree(memory[i],0,MEM_RELEASE));
    wh_put64(b,pipeline.id);CALL(37,b,8,NULL,0);
    CHECK(!d.typed_resources&&!d.addressed_buffers&&!d.addressed_attachments);
    CALL(2,NULL,0,NULL,0);wh_rpc_disconnect(&d.rpc);free(root);
    if(external_buffer)puts("V07 MIXED_BUFFER_E2E PASS bytes=256 submissions=2 buffer_copies=3 rejected=4 guard_page=1");
    else if(mixed)puts("V07 MIXED_EXTERNAL_E2E PASS bytes=256 submissions=2 transitions=4 image_copies=2 buffer_copies=1 barrier=1");
    if(tiled)printf("V07 RAW_TILED_SRV_E2E PASS shape=%s bytes=256 alias_rejected=1 layer_range=%s\n",array?"array":"plane",array?"1:2":"0:1");
    else if(raw)printf("V07 RAW_LINEAR_SRV_E2E PASS dimension=%s bytes=256 copied=1 malformed_rejected=1 unowned_rejected=1\n",plane?"2D":"1D");
    puts("V07 TYPED_TEXTURE_E2E PASS bytes=256 dispatches=2 partial_write=1 padding=1 rejected=2");return 0;
}
