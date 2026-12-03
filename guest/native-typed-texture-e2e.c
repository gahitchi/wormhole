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
    BYTE *memory[3];Resource *images[2]={0};
    for(unsigned i=0;i<3;i++){memory[i]=VirtualAlloc(NULL,65536,MEM_RESERVE|MEM_COMMIT,PAGE_READWRITE);CHECK(memory[i]);}
    uint64_t extent[2],align;
    for(unsigned i=0;i<2;i++){
        D3D12_RESOURCE_DESC shape={.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE1D,.Width=8,.Height=1,.DepthOrArraySize=1,.MipLevels=1,
            .Format=DXGI_FORMAT_R32G32B32A32_FLOAT,.SampleDesc={1,0},.Layout=(D3D12_TEXTURE_LAYOUT)256,
            .Flags=i?D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS:0};
        CHECK(SUCCEEDED(retail_xg_requirements(&d,&shape,&extent[i],&align)));
        CHECK(extent[i]>128&&extent[i]<=65536&&align==256);
        CHECK(SUCCEEDED(retail_address_texture(&d,(uintptr_t)memory[i],&shape,
            i?D3D12_RESOURCE_STATE_UNORDERED_ACCESS:D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,NULL,&IID_ID3D12Resource,(void **)&images[i])));
        memset(memory[i],i?0x5a:0xa5,(size_t)extent[i]);
    }
    D3D12_RESOURCE_DESC shape={.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER,.Width=1024,.Height=1,.DepthOrArraySize=1,.MipLevels=1,
        .SampleDesc={1,0},.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    Resource *cb=NULL;
    CHECK(SUCCEEDED(retail_address_buffer(&d,(uintptr_t)memory[2],&shape,D3D12_RESOURCE_STATE_COMMON,NULL,&IID_ID3D12Resource,(void **)&cb)));
    uint32_t records[32]={0};Heap heap={0};heap.obj=(Obj){.refs=1,.kind=HEAP,.parent=&d};
    heap.base=(uintptr_t)records;heap.desc.Type=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
    heap.desc.Flags=D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE;heap.desc.NumDescriptors=4;
    heap.free_arena=(DescriptorFree)(uintptr_t)1;d.heaps=&heap;
    retail_srv(&d,images[0],NULL,(D3D12_CPU_DESCRIPTOR_HANDLE){.ptr=heap.base+64});
    retail_uav(&d,images[1],NULL,NULL,(D3D12_CPU_DESCRIPTOR_HANDLE){.ptr=heap.base});
    D3D12_CONSTANT_BUFFER_VIEW_DESC desc={.BufferLocation=(uintptr_t)memory[2]+256,.SizeInBytes=32};
    retail_cbv(&d,&desc,(D3D12_CPU_DESCRIPTOR_HANDLE){.ptr=heap.base+96});
    CHECK(images[0]->typed_registered&&images[1]->typed_registered&&cb->typed_registered);
    Allocator alloc={0};alloc.obj=(Obj){.refs=1,.kind=ALLOC,.parent=&d};alloc.type=D3D12_COMMAND_LIST_TYPE_COMPUTE;
    List list={0};list.obj=(Obj){.vt=retail_list6_vt,.refs=1,.kind=LIST,.parent=&d};list.phase=OPEN;list.allocator=&alloc;
    bind_compute_root(&list,root);bind_pipeline(&list,&pipeline);
    Heap *heaps[]={&heap};bind_descriptor_heaps(&list,1,heaps);
    bind_compute_table(&list,0,(D3D12_GPU_DESCRIPTOR_HANDLE){.ptr=heap.base});
    dispatch_compute(&list,4,1,1);CHECK(SUCCEEDED(list.error)&&list.dispatch_count==1);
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
        memcpy(memory[0],input,sizeof(input));memcpy(memory[1],initial,sizeof(initial));memcpy(memory[2]+256,params,sizeof(params));
        execute_ordered(&q,1,submitted);
        memcpy(output,memory[1],sizeof(output));
        for(unsigned j=0;j<32;j++)CHECK(output[j]==(j<16?input[j]*mul+add:initial[j]));
        CHECK(!memcmp(memory[0],input,sizeof(input)));
        for(uint64_t j=128;j<extent[1];j++)CHECK(memory[1][j]==0x5a);
        for(uint64_t j=128;j<extent[0];j++)CHECK(memory[0][j]==0xa5);
    }
    clear_list(&list);free(list.dispatches);
    CHECK(images[0]->obj.refs==1&&images[1]->obj.refs==1&&cb->obj.refs==1);
    release(&images[0]->obj);release(&images[1]->obj);release(&cb->obj);
    for(unsigned i=0;i<3;i++)CHECK(VirtualFree(memory[i],0,MEM_RELEASE));
    wh_put64(b,pipeline.id);CALL(37,b,8,NULL,0);
    CHECK(!d.typed_resources&&!d.addressed_buffers&&!d.addressed_attachments);
    CALL(2,NULL,0,NULL,0);wh_rpc_disconnect(&d.rpc);free(root);
    puts("V07 TYPED_TEXTURE_E2E PASS bytes=256 dispatches=2 partial_write=1 padding=1 rejected=2");return 0;
}
