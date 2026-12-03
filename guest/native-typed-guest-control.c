/* SPDX-License-Identifier: GPL-3.0-only */
/* Deterministic guest-side ABI control. The Rust wire suite separately
 * qualifies the real Vulkan dispatch; this fixture mocks only the RPC peer. */
#define wh_rpc_call wh_control_rpc_call
#include "xbox-native-provider.c"
#undef wh_rpc_call
#define CHECK(x) do{if(!(x)){fprintf(stderr,"V07 GUEST CONTROL FAIL line=%d %s\n",__LINE__,#x);return 1;}}while(0)
static unsigned captures,submits,releases;
static int reject_capture;
int32_t wh_control_rpc_call(WhRpc *rpc,uint32_t op,const void *body,size_t n,void *out,size_t out_n){
    (void)rpc;
    const uint8_t *b=body;
    if(op==82&&n==8&&out_n==12&&wh_get64(b)==90){
        wh_put32(out,1);wh_put32((uint8_t *)out+4,4);wh_put32((uint8_t *)out+8,8);return 0;
    }
    if(op==83&&n==136&&out_n==8&&wh_get64(b)==90){
        if(wh_get32(b+8)!=101||wh_get64(b+40)||wh_get64(b+48)||wh_get64(b+56)||wh_get64(b+64)||
           wh_get32(b+72)!=102||wh_get64(b+104)!=103||wh_get64(b+112)!=256||
           wh_get64(b+120)!=32||wh_get32(b+128)!=0x57484342||wh_get32(b+132))return -1;
        if(reject_capture)return -1;
        captures++;wh_put64(out,700);return 0;
    }
    if(op==40&&n==56&&!out_n&&wh_get64(b)==79&&wh_get64(b+8)==700&&
        wh_get64(b+16)==8&&wh_get64(b+24)==2&&wh_get64(b+32)==1&&!wh_get64(b+40)&&!wh_get64(b+48)){
        submits++;return 0;
    }
    if(op==81&&n==8&&!out_n&&wh_get64(b)==700){releases++;return 0;}
    return -1;
}
int main(void){
    CHECK(!_putenv("WORMHOLE_NATIVE_RETAIL_TYPED_GUEST=1"));
    Device d={0},foreign={0};d.obj.refs=1;d.compute_enabled=1;foreign.obj.refs=1;
    Resource src={0},dst={0},cb={0},external={0};
    src.obj=(Obj){.refs=1,.kind=RES,.parent=&d};src.id=101;src.desc.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D;src.state=D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
    dst.obj=(Obj){.refs=1,.kind=RES,.parent=&d};dst.id=102;dst.desc.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D;dst.state=D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
    cb.obj=(Obj){.refs=1,.kind=RES,.parent=&d};cb.id=103;cb.va=0x80000000;cb.placed=1;cb.desc.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER;cb.desc.Width=1024;
    external.obj=(Obj){.refs=1,.kind=RES,.parent=&d};external.id=104;external.desc.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D;external.xg_addressed=1;
    typed_register(&src);typed_register(&dst);typed_register(&cb);typed_register(&external);
    CHECK(!external.typed_registered);CHECK(!typed_retain(&foreign,101,0,0,NULL));
    uint32_t records[32]={101,1,2,3,4,5,6,7, 9,9,9,9,9,9,9,9, 102,1,2,3,4,5,6,7,
        0x80000100,16u<<16,2,0xfacu|(77u<<12)|(1u<<24)|(1u<<28),0,0,0,0};
    Heap heap={0};heap.obj=(Obj){.refs=1,.kind=HEAP,.parent=&d};heap.base=(uintptr_t)records;
    heap.desc.Type=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;heap.desc.Flags=D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE;heap.desc.NumDescriptors=4;
    /* Non-null marks an arena; this borrowed stack fixture never frees it. */
    heap.free_arena=(DescriptorFree)(uintptr_t)1;
    Root root={0};root.obj=(Obj){.refs=1,.kind=ROOT,.parent=&d};root.compute=1;root.metadata_only=1;
    Pipeline pipeline={0};pipeline.obj=(Obj){.refs=1,.kind=PIPELINE,.parent=&d};pipeline.root=&root;pipeline.compute=1;pipeline.retail_compute=1;pipeline.id=90;
    Allocator alloc={0};alloc.obj=(Obj){.refs=1,.kind=ALLOC,.parent=&d};alloc.type=D3D12_COMMAND_LIST_TYPE_COMPUTE;
    List list={0};list.obj=(Obj){.vt=retail_list6_vt,.refs=1,.kind=LIST,.parent=&d};list.phase=OPEN;list.allocator=&alloc;
    list.compute_root=&root;list.pipeline=&pipeline;list.bound_heaps[0]=&heap;list.args.table_handle=heap.base;
    TypedSnapshot *snap=NULL;
    heap.desc.NumDescriptors=3;CHECK(FAILED(capture_typed_guest(&list,&snap)));heap.desc.NumDescriptors=4;
    records[26]=0;CHECK(FAILED(capture_typed_guest(&list,&snap)));records[26]=2;
    records[24]=0x80000400;CHECK(FAILED(capture_typed_guest(&list,&snap)));records[24]=0x80000100;
    records[0]=104;CHECK(FAILED(capture_typed_guest(&list,&snap)));records[0]=101;
    reject_capture=1;CHECK(FAILED(capture_typed_guest(&list,&snap)));reject_capture=0;
    CHECK(src.obj.refs==1&&dst.obj.refs==1&&cb.obj.refs==1&&!captures&&!releases);
    dispatch_compute(&list,8,2,1);CHECK(SUCCEEDED(list.error)&&list.dispatch_count==1&&captures==1);
    CHECK(src.obj.refs==2&&dst.obj.refs==2&&cb.obj.refs==2);
    /* Heap rewrite must not alter an already captured dispatch. */
    memset(records,0,sizeof(records));
    list.phase=CLOSED;
    List *clone=snapshot_list(&list);CHECK(clone&&clone->dispatches[0].typed->refs==2);
    Queue q={0};q.obj.parent=&d;q.type=D3D12_COMMAND_LIST_TYPE_COMPUTE;
    List *submitted[]={clone};execute_ordered(&q,1,submitted);CHECK(submits==1);
    InterlockedDecrement(&clone->allocator->deferred);release(&clone->obj);
    CHECK(!releases&&src.obj.refs==2);
    typed_snapshot_release(list.dispatches[0].typed);release(&pipeline.obj);free(list.dispatches);
    CHECK(releases==1&&src.obj.refs==1&&dst.obj.refs==1&&cb.obj.refs==1&&pipeline.obj.refs==1);
    typed_unregister(&src);typed_unregister(&dst);typed_unregister(&cb);
    CHECK(!d.typed_resources&&!typed_retain(&d,101,0,0,NULL));
    puts("V07 TYPED_GUEST_CONTROL PASS snapshots=1 deferred=1 dispatches=1 rejected=5");return 0;
}
