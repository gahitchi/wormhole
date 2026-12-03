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
    Resource images[2]={0};
    for(unsigned i=0;i<2;i++){
        wh_put32(b,8);wh_put32(b+4,2);wh_put32(b+8,2);wh_put32(b+12,i?4:0);
        CALL(20,b,16,reply,8);
        Resource *r=&images[i];r->obj=(Obj){.refs=1,.kind=RES,.parent=&d};r->id=wh_get64(reply);
        r->desc=(D3D12_RESOURCE_DESC){.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D,.Width=8,.Height=2,.DepthOrArraySize=1,.MipLevels=1,
            .Format=DXGI_FORMAT_R32G32B32A32_FLOAT,.SampleDesc={1,0},.Flags=i?D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS:0};
        r->state=i?D3D12_RESOURCE_STATE_UNORDERED_ACCESS:D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
    }
    wh_put64(b,1024);CALL(10,b,8,reply,8);uint64_t staging=wh_get64(reply);
    float pixels[128];for(unsigned i=0;i<128;i++)pixels[i]=(float)i-30.0f;
    wh_put64(b,staging);wh_put64(b+8,0);memcpy(b+16,pixels,sizeof(pixels));
    CALL(11,b,16+sizeof(pixels),NULL,0);
    for(unsigned i=0;i<2;i++){
        uint64_t row[]={4,images[i].id,staging,256*i,128,0};
        for(unsigned j=0;j<6;j++)wh_put64(b+8*j,row[j]);CALL(21,b,48,NULL,0);
    }
    wh_put64(b,1024);CALL(29,b,8,reply,8);
    Resource cb={0};cb.obj=(Obj){.refs=1,.kind=RES,.parent=&d};cb.id=wh_get64(reply);cb.va=0x80000000;cb.placed=1;
    cb.desc.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER;cb.desc.Width=1024;
    typed_register(&cb);
    float params[8]={2,2,2,2,1,1,1,1};wh_put64(b,staging);wh_put64(b+8,512);memcpy(b+16,params,sizeof(params));CALL(11,b,48,NULL,0);
    uint64_t copy[]={staging,512,cb.id,256,32};for(unsigned j=0;j<5;j++)wh_put64(b+8*j,copy[j]);CALL(16,b,40,NULL,0);
    uint32_t records[32]={0};Heap heap={0};heap.obj=(Obj){.refs=1,.kind=HEAP,.parent=&d};
    heap.base=(uintptr_t)records;heap.desc.Type=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
    heap.desc.Flags=D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE;heap.desc.NumDescriptors=4;
    heap.free_arena=(DescriptorFree)(uintptr_t)1;d.heaps=&heap;
    retail_srv(&d,&images[0],NULL,(D3D12_CPU_DESCRIPTOR_HANDLE){.ptr=heap.base+64});
    retail_uav(&d,&images[1],NULL,NULL,(D3D12_CPU_DESCRIPTOR_HANDLE){.ptr=heap.base});
    D3D12_CONSTANT_BUFFER_VIEW_DESC desc={.BufferLocation=cb.va+256,.SizeInBytes=32};
    retail_cbv(&d,&desc,(D3D12_CPU_DESCRIPTOR_HANDLE){.ptr=heap.base+96});
    CHECK(images[0].typed_registered&&images[1].typed_registered);
    Allocator alloc={0};alloc.obj=(Obj){.refs=1,.kind=ALLOC,.parent=&d};alloc.type=D3D12_COMMAND_LIST_TYPE_COMPUTE;
    List list={0};list.obj=(Obj){.vt=retail_list6_vt,.refs=1,.kind=LIST,.parent=&d};list.phase=OPEN;list.allocator=&alloc;
    bind_compute_root(&list,root);bind_pipeline(&list,&pipeline);
    Heap *heaps[]={&heap};bind_descriptor_heaps(&list,1,heaps);
    bind_compute_table(&list,0,(D3D12_GPU_DESCRIPTOR_HANDLE){.ptr=heap.base});
    dispatch_compute(&list,8,2,1);CHECK(SUCCEEDED(list.error)&&list.dispatch_count==1);
    memset(records,0,sizeof(records));list.phase=CLOSED;
    List *clone=snapshot_list(&list);CHECK(clone);
    clear_list(&list);free(list.dispatches);
    CHECK(images[0].obj.refs==2&&images[1].obj.refs==2&&cb.obj.refs==2);
    Queue q={0};q.obj.parent=&d;q.type=D3D12_COMMAND_LIST_TYPE_COMPUTE;
    List *submitted[]={clone};execute_ordered(&q,1,submitted);
    uint64_t row[]={2,images[1].id,staging,256,128,0};
    for(unsigned j=0;j<6;j++)wh_put64(b+8*j,row[j]);CALL(21,b,48,NULL,0);
    float output[64];wh_put64(b,staging);wh_put64(b+8,256);wh_put32(b+16,sizeof(output));CALL(12,b,20,output,sizeof(output));
    for(unsigned i=0;i<64;i++)CHECK(output[i]==pixels[i]*2.0f+1.0f);
    wh_put64(b,cb.id);CHECK(wh_rpc_call(&d.rpc,28,b,8,NULL,0)==-1);
    InterlockedDecrement(&clone->allocator->deferred);release(&clone->obj);
    CHECK(images[0].obj.refs==1&&images[1].obj.refs==1&&cb.obj.refs==1);
    /* Real addressed CBV: the inaccessible neighboring page must never
     * be copied. Record before the CPU writes the final constant values. */
    CHECK(!_putenv("WORMHOLE_NATIVE_RETAIL_TYPED_ADDRESS_SYNC=1"));
    BYTE *memory=VirtualAlloc(NULL,8192,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);CHECK(memory);
    DWORD old;CHECK(VirtualProtect(memory+4096,4096,PAGE_NOACCESS,&old));
    D3D12_RESOURCE_DESC shape={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=8192,.Height=1,
        .DepthOrArraySize=1,.MipLevels=1,.SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    Resource *addressed=NULL;
    CHECK(SUCCEEDED(retail_address_buffer(&d,(uintptr_t)memory,&shape,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,(void **)&addressed)));
    CHECK(addressed&&addressed->typed_registered);
    retail_srv(&d,&images[0],NULL,(D3D12_CPU_DESCRIPTOR_HANDLE){.ptr=heap.base+64});
    retail_uav(&d,&images[1],NULL,NULL,(D3D12_CPU_DESCRIPTOR_HANDLE){.ptr=heap.base});
    desc.BufferLocation=(uintptr_t)memory+256;
    retail_cbv(&d,&desc,(D3D12_CPU_DESCRIPTOR_HANDLE){.ptr=heap.base+96});
    List addressed_list={0};addressed_list.obj=(Obj){.vt=retail_list6_vt,.refs=1,.kind=LIST,.parent=&d};
    addressed_list.phase=OPEN;addressed_list.allocator=&alloc;
    bind_compute_root(&addressed_list,root);bind_pipeline(&addressed_list,&pipeline);
    bind_descriptor_heaps(&addressed_list,1,heaps);
    bind_compute_table(&addressed_list,0,(D3D12_GPU_DESCRIPTOR_HANDLE){.ptr=heap.base});
    /* Reject even a partial overlap with a second registered owner. */
    Resource *overlap=NULL;shape.Width=32;
    CHECK(SUCCEEDED(retail_address_buffer(&d,(uintptr_t)memory+272,&shape,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,(void **)&overlap)));
    TypedSnapshot *invalid=NULL;CHECK(FAILED(capture_typed_guest(&addressed_list,&invalid))&&!invalid);
    release(&overlap->obj);
    dispatch_compute(&addressed_list,8,2,1);CHECK(SUCCEEDED(addressed_list.error)&&addressed_list.dispatch_count==1);
    addressed_list.phase=CLOSED;
    List *addressed_submitted[]={&addressed_list};
    for(unsigned pass=0;pass<2;pass++){
        float mul=pass?4.0f:3.0f,add=pass?-2.0f:7.0f;
        float live[8]={mul,mul,mul,mul,add,add,add,add};memcpy(memory+256,live,sizeof(live));
        execute_ordered(&q,1,addressed_submitted);
        for(unsigned j=0;j<6;j++)wh_put64(b+8*j,row[j]);CALL(21,b,48,NULL,0);
        wh_put64(b,staging);wh_put64(b+8,256);wh_put32(b+16,sizeof(output));CALL(12,b,20,output,sizeof(output));
        for(unsigned i=0;i<64;i++)CHECK(output[i]==pixels[i]*mul+add);
    }
    clear_list(&addressed_list);free(addressed_list.dispatches);
    CHECK(addressed->obj.refs==1);release(&addressed->obj);
    CHECK(VirtualFree(memory,0,MEM_RELEASE));
    puts("V07 TYPED_ADDRESS_CBV_E2E PASS bytes=512 dispatches=2 overlap_rejected=1 guard_page=1");
    for(unsigned i=0;i<2;i++){typed_unregister(&images[i]);wh_put64(b,images[i].id);CALL(22,b,8,NULL,0);}
    typed_unregister(&cb);wh_put64(b,cb.id);CALL(28,b,8,NULL,0);
    wh_put64(b,pipeline.id);CALL(37,b,8,NULL,0);
    wh_put64(b,staging);CALL(15,b,8,NULL,0);
    CHECK(!d.typed_resources);CALL(2,NULL,0,NULL,0);wh_rpc_disconnect(&d.rpc);free(root);
    puts("V07 TYPED_GUEST_E2E PASS bytes=256 deferred=1 native_dispatch=1");return 0;
}
