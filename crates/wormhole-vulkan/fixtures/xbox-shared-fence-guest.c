/* SPDX-License-Identifier: GPL-3.0-only */
/* Compile the provider into this independent PE fixture so the internal
 * unnamed handle helpers can be exercised without guessing Xbox slots. */
#include "xbox-native-provider.c"
#define CHECK(x) do{if(!(x)){fprintf(stderr,"shared fence failed line %d: %s\n",__LINE__,#x);return 1;}}while(0)

typedef struct { uint64_t done; int fail_poll,fail_wait; } MockTimeline;
static HRESULT mock_poll(void *ctx,uint64_t *value){
    MockTimeline *m=ctx;if(m->fail_poll)return E_FAIL;
    *value=m->done;return S_OK;
}
static HRESULT mock_wait(void *ctx,uint64_t ticket){
    MockTimeline *m=ctx;if(m->fail_wait)return E_FAIL;
    if(m->done<ticket)m->done=ticket;
    return S_OK;
}
static const uint64_t pattern_a=UINT64_C(0x1234567887654321);
static const uint64_t pattern_b=UINT64_C(0x8765432112345678);
typedef struct { WhFence *f; MockTimeline *m; uint64_t pattern; } Race;
static DWORD WINAPI race_worker(void *arg){
    Race *r=arg;
    for(unsigned i=0;i<2000;i++){
        uint64_t v=0;
        if(FAILED(wh_fence_signal(r->f,mock_poll,r->m,0,r->pattern))||
           FAILED(wh_fence_completed(r->f,mock_poll,r->m,&v))||
           (v!=pattern_a&&v!=pattern_b))return 1;
    }
    return 0;
}
static int controls(void){
    WhFence a,b,foreign,local,invalid;
    WhFenceDomain domain={0},other={0};
    MockTimeline m={0};
    uint64_t value=0;
    HANDLE h=NULL,dup=NULL,bad=NULL,event=NULL;
    CHECK(wh_fence_create(&local,&domain,4,0)==S_OK);
    CHECK(wh_fence_export(&local,&h)==E_INVALIDARG&&!h);
    CHECK(wh_fence_signal(&local,mock_poll,&m,0,1)==S_OK);
    CHECK(wh_fence_completed(&local,mock_poll,&m,&value)==S_OK&&value==1);
    wh_fence_destroy(&local);
    CHECK(wh_fence_create(&a,&domain,5,1)==S_OK);
    CHECK(wh_fence_export(&a,&h)==S_OK&&h);
    CHECK(DuplicateHandle(GetCurrentProcess(),h,GetCurrentProcess(),&dup,0,FALSE,DUPLICATE_SAME_ACCESS));
    CHECK(CloseHandle(h));
    CHECK(wh_fence_open(&b,&domain,dup)==S_OK);
    CHECK(wh_fence_create(&foreign,&other,0,1)==S_OK);
    CHECK(FAILED(wh_fence_open(&invalid,&other,dup)));
    wh_fence_destroy(&foreign);
    event=CreateEventW(NULL,TRUE,FALSE,NULL);CHECK(event);
    CHECK(FAILED(wh_fence_open(&invalid,&domain,event)));
    bad=CreateFileMappingW(INVALID_HANDLE_VALUE,NULL,PAGE_READWRITE,0,sizeof(WhFenceState),NULL);
    CHECK(bad&&FAILED(wh_fence_open(&invalid,&domain,bad)));
    CHECK(CloseHandle(bad));
    CHECK(wh_fence_completed(&b,mock_poll,&m,&value)==S_OK&&value==5);
    CHECK(wh_fence_signal(&a,mock_poll,&m,8,UINT64_C(0x100000005))==S_OK);
    CHECK(wh_fence_completed(&b,mock_poll,&m,&value)==S_OK&&value==5);
    CHECK(wh_fence_signal(&b,mock_poll,&m,0,77)==E_NOTIMPL);
    CHECK(wh_fence_on_completion(&b,mock_poll,mock_wait,&m,UINT64_C(0x100000005),event)==E_NOTIMPL);
    CHECK(WaitForSingleObject(event,0)==WAIT_TIMEOUT);
    m.fail_poll=1;value=99;
    CHECK(wh_fence_completed(&b,mock_poll,&m,&value)==E_FAIL&&value==99);
    m.fail_poll=0;m.fail_wait=1;
    CHECK(wh_fence_on_completion(&b,mock_poll,mock_wait,&m,UINT64_C(0x100000005),NULL)==E_FAIL);
    CHECK(wh_fence_completed(&a,mock_poll,&m,&value)==S_OK&&value==5);
    m.fail_wait=0;
    CHECK(wh_fence_on_completion(&b,mock_poll,mock_wait,&m,UINT64_C(0x100000005),NULL)==S_OK&&m.done==8);
    CHECK(wh_fence_completed(&a,mock_poll,&m,&value)==S_OK&&value==UINT64_C(0x100000005));
    CHECK(wh_fence_on_completion(&a,mock_poll,mock_wait,&m,value,event)==S_OK);
    CHECK(WaitForSingleObject(event,0)==WAIT_OBJECT_0);
    CHECK(CloseHandle(event));
    CHECK(wh_fence_signal(&b,mock_poll,&m,0,pattern_a)==S_OK);
    Race args[2]={{&a,&m,pattern_a},{&b,&m,pattern_b}};
    HANDLE threads[2];
    for(unsigned i=0;i<2;i++){threads[i]=CreateThread(NULL,0,race_worker,&args[i],0,NULL);CHECK(threads[i]);}
    CHECK(WaitForMultipleObjects(2,threads,TRUE,10000)==WAIT_OBJECT_0);
    for(unsigned i=0;i<2;i++){DWORD code=1;CHECK(GetExitCodeThread(threads[i],&code)&&code==0);CHECK(CloseHandle(threads[i]));}
    CHECK(wh_fence_signal(&a,mock_poll,&m,0,3)==S_OK); /* legal D3D12 rewind */
    wh_fence_destroy(&a);
    wh_fence_destroy(&b);
    /* Only the external duplicate retains the kernel section now. */
    CHECK(wh_fence_open(&b,&domain,dup)==S_OK);
    CHECK(CloseHandle(dup));
    CHECK(wh_fence_completed(&b,mock_poll,&m,&value)==S_OK&&value==3);
    wh_fence_destroy(&b);
    puts("V07 SHARED FENCE CONTROL PASS aliases=1 lifetime=1 pending=1 errors=1 rewind=1 concurrency=1");
    return 0;
}
/* Test the actual shared FIFO through two independent mapped views.
 * A synthetic timeline is necessary to force multiple incomplete tickets
 * because the current native host permits only one in-flight batch. */
static int ordered_controls(void){
    WhFence a,b;
    WhFenceDomain domain={0};
    MockTimeline m={0};
    uint64_t v=0,ticket=0;
    HANDLE h=NULL;
    CHECK(wh_fence_create(&a,&domain,1,1)==S_OK);
    CHECK(wh_fence_export(&a,&h)==S_OK);
    CHECK(wh_fence_open(&b,&domain,h)==S_OK);
    CHECK(CloseHandle(h));
    CHECK(wh_fence_signal(&a,mock_poll,&m,10,100)==S_OK);
    CHECK(wh_fence_signal(&b,mock_poll,&m,10,200)==S_OK);
    CHECK(wh_fence_signal(&a,mock_poll,&m,11,3)==S_OK);
    CHECK(wh_fence_signal(&b,mock_poll,&m,12,UINT64_C(0x100000005))==S_OK);
    CHECK(wh_fence_signal(&a,mock_poll,&m,9,500)==E_NOTIMPL);
    CHECK(wh_fence_completed(&b,mock_poll,&m,&v)==S_OK&&v==1);
    CHECK(wh_fence_prepare_wait(&b,mock_poll,&m,150,&ticket)==S_OK&&ticket==10);
    CHECK(wh_fence_prepare_wait(&b,mock_poll,&m,UINT64_C(0x100000005),&ticket)==S_OK&&ticket==12);
    CHECK(wh_fence_prepare_wait(&b,mock_poll,&m,UINT64_MAX,&ticket)==E_NOTIMPL);
    m.fail_wait=1;
    CHECK(wh_fence_finish_wait(&a,mock_wait,&m,10)==E_FAIL);
    CHECK(wh_fence_completed(&b,mock_poll,&m,&v)==S_OK&&v==1);
    m.fail_wait=0;
    CHECK(wh_fence_finish_wait(&a,mock_wait,&m,10)==S_OK);
    CHECK(wh_fence_completed(&b,mock_poll,&m,&v)==S_OK&&v==200);
    m.done=11;
    CHECK(wh_fence_completed(&a,mock_poll,&m,&v)==S_OK&&v==3);
    m.done=12;
    CHECK(wh_fence_completed(&b,mock_poll,&m,&v)==S_OK&&v==UINT64_C(0x100000005));
    /* A stale waiter must not rewind the value to a retired signal. */
    CHECK(wh_fence_finish_wait(&a,mock_wait,&m,10)==S_OK);
    CHECK(wh_fence_completed(&b,mock_poll,&m,&v)==S_OK&&v==UINT64_C(0x100000005));
    /* Fill the ring after nonzero head movement; verify wrap and recovery. */
    for(uint32_t i=0;i<WH_FENCE_PENDING_LIMIT;i++)
        CHECK(wh_fence_signal(&a,mock_poll,&m,13+i,1000+i)==S_OK);
    CHECK(wh_fence_signal(&b,mock_poll,&m,13+WH_FENCE_PENDING_LIMIT,9999)==E_OUTOFMEMORY);
    m.done=13;
    CHECK(wh_fence_completed(&b,mock_poll,&m,&v)==S_OK&&v==1000);
    CHECK(wh_fence_signal(&b,mock_poll,&m,13+WH_FENCE_PENDING_LIMIT,9999)==S_OK);
    CHECK(wh_fence_finish_wait(&a,mock_wait,&m,13+WH_FENCE_PENDING_LIMIT)==S_OK);
    CHECK(wh_fence_completed(&b,mock_poll,&m,&v)==S_OK&&v==9999);
    CHECK(wh_fence_signal(&a,mock_poll,&m,0,2)==S_OK);
    CHECK(wh_fence_completed(&b,mock_poll,&m,&v)==S_OK&&v==2);
    wh_fence_destroy(&a);wh_fence_destroy(&b);
    puts("V07 SHARED FENCE ORDERED PASS fifo=1 rewind=1 repeated-ticket=1 capacity=64 stale-wait=1");
    return 0;
}
/* Deterministically hold a native ticket incomplete until the test opens
 * its gate. This exercises the actual provider worker, not a mock worker. */
typedef struct { MockTimeline timeline; HANDLE gate; } GatedTimeline;
static HRESULT gated_poll(void *ctx,uint64_t *value){
    GatedTimeline *g=ctx;return mock_poll(&g->timeline,value);
}
static HRESULT gated_wait(void *ctx,uint64_t ticket){
    GatedTimeline *g=ctx;
    if(WaitForSingleObject(g->gate,10000)!=WAIT_OBJECT_0)return E_FAIL;
    return mock_wait(&g->timeline,ticket);
}
static int event_controls(void){
    WhFenceDomain domain={0};
    GatedTimeline g={{0},NULL};
    g.gate=CreateEventW(NULL,TRUE,FALSE,NULL);CHECK(g.gate);
    Fence *f=calloc(1,sizeof(*f));CHECK(f);
    init_obj(&f->obj,fence_vt,FENCE,NULL);
    CHECK(wh_fence_create(&f->backing,&domain,0,1)==S_OK);
    HANDLE section=NULL;WhFence alias;
    CHECK(wh_fence_export(&f->backing,&section)==S_OK);
    CHECK(wh_fence_open(&alias,&domain,section)==S_OK);
    CHECK(CloseHandle(section));
    HANDLE event=CreateEventW(NULL,TRUE,FALSE,NULL),observer=NULL;
    CHECK(event);
    CHECK(DuplicateHandle(GetCurrentProcess(),event,GetCurrentProcess(),&observer,0,FALSE,DUPLICATE_SAME_ACCESS));
    CHECK(fence_register_event(f,1,INVALID_HANDLE_VALUE,gated_poll,gated_wait,&g)==E_INVALIDARG);
    /* Register before a GPU signal exists, then signal via a separate
       section mapping. The real worker waits for the gated ticket. */
    CHECK(fence_register_event(f,UINT64_C(0x100000009),event,gated_poll,gated_wait,&g)==S_OK);
    CHECK(WaitForSingleObject(observer,0)==WAIT_TIMEOUT);
    CHECK(wh_fence_signal(&alias,gated_poll,&g,9,UINT64_C(0x100000009))==S_OK);
    CHECK(CloseHandle(event)); /* Worker owns its duplicate. */
    CHECK(WaitForSingleObject(observer,0)==WAIT_TIMEOUT);
    uint64_t v=99;
    CHECK(wh_fence_completed(&alias,gated_poll,&g,&v)==S_OK&&v==0);
    CHECK(release(&f->obj)==1); /* Worker retains the original backing. */
    CHECK(SetEvent(g.gate));
    CHECK(WaitForSingleObject(observer,10000)==WAIT_OBJECT_0);
    CHECK(wh_fence_completed(&alias,gated_poll,&g,&v)==S_OK&&v==UINT64_C(0x100000009));
    CHECK(CloseHandle(observer));CHECK(CloseHandle(g.gate));
    wh_fence_destroy(&alias);
    CHECK(InterlockedCompareExchange(&wh_fence_event_workers,0,0)==0);
    puts("V07 SHARED FENCE EVENT PASS pending=1 duplicate=1 lifetime=1 no-early-signal=1");
    return 0;
}
/* Deterministically capture a transient CPU signal and then rewind
 * before consuming the assigned condition. Different fences cannot
 * wake this waiter, and cancellation must unlink the registration. */
static int future_event_controls(void){
    WhFenceDomain domain={0};WhFence a,b,foreign;MockTimeline m={0};
    HANDLE h=NULL;
    CHECK(wh_fence_create(&a,&domain,0,1)==S_OK);
    CHECK(wh_fence_export(&a,&h)==S_OK);
    CHECK(wh_fence_open(&b,&domain,h)==S_OK);CHECK(CloseHandle(h));
    CHECK(wh_fence_create(&foreign,&domain,0,1)==S_OK);
    WhFenceWaiter pending,cancelled;
    CHECK(wh_fence_register_waiter(&a,mock_poll,&m,99,&pending)==S_OK&&!pending.ready);
    CHECK(wh_fence_register_waiter(&b,mock_poll,&m,99,&cancelled)==S_OK&&!cancelled.ready);
    wh_fence_cancel_waiter(&cancelled);
    CHECK(wh_fence_signal(&foreign,mock_poll,&m,0,99)==S_OK&&!pending.ready);
    CHECK(wh_fence_signal(&b,mock_poll,&m,0,99)==S_OK);
    CHECK(wh_fence_signal(&a,mock_poll,&m,0,1)==S_OK);
    CHECK(pending.ready&&!cancelled.ready);
    uint64_t ticket=UINT64_MAX;
    CHECK(wh_fence_await_assignment(&pending,&ticket)==S_OK&&ticket==0);
    CHECK(wh_fence_waiters==NULL);
    wh_fence_destroy(&a);wh_fence_destroy(&b);wh_fence_destroy(&foreign);
    puts("V07 FUTURE EVENT PASS alias=1 rewind=1 isolation=1 cancellation=1");
    return 0;
}
static HRESULT open_alias(Device *d,HANDLE handle,Fence **out){
    *out=NULL;
    Fence *f=calloc(1,sizeof(*f));if(!f)return E_OUTOFMEMORY;
    HRESULT hr=wh_fence_open(&f->backing,&d->fence_domain,handle);
    if(FAILED(hr)){free(f);return hr;}
    init_obj(&f->obj,fence_vt,FENCE,d);
    *out=f;
    return S_OK;
}
static int address_controls(void){
    WhFence a,b;WhFenceDomain d={0};MockTimeline m={0};HANDLE h=NULL;
    const volatile uint64_t *p=NULL,*q=NULL;
    CHECK(wh_fence_create(&a,&d,7,1)==S_OK);
    CHECK(wh_fence_export(&a,&h)==S_OK);
    CHECK(wh_fence_open(&b,&d,h)==S_OK);CHECK(CloseHandle(h));
    CHECK(wh_fence_signal_addressable(&a,mock_poll,mock_wait,&m,10,100)==S_OK);
    CHECK(m.done==0); /* unexposed fences keep asynchronous behavior */
    CHECK(wh_fence_get_address(&b,mock_wait,&m,&p)==S_OK&&p&&*p==100&&m.done==10);
    CHECK(((uintptr_t)p&7)==0);
    CHECK(wh_fence_get_address(&b,mock_wait,&m,&q)==S_OK&&q==p);
    CHECK(wh_fence_signal_addressable(&a,mock_poll,mock_wait,&m,11,UINT64_C(0x100000005))==S_OK);
    CHECK(*p==UINT64_C(0x100000005)&&m.done==11);
    CHECK(wh_fence_signal_addressable(&a,mock_poll,mock_wait,&m,0,3)==S_OK&&*p==3);
    m.fail_wait=1;
    CHECK(wh_fence_signal_addressable(&a,mock_poll,mock_wait,&m,12,9)==E_FAIL&&*p==3);
    m.fail_wait=0;
    CHECK(wh_fence_flush_address(&a,mock_wait,&m,0)==S_OK&&*p==9);
    wh_fence_destroy(&a);CHECK(*p==9);wh_fence_destroy(&b);
    puts("V07 FENCE_ADDRESS_CONTROL PASS stable=1 aliases=1 pending=1 rewind=1 failure=1");
    return 0;
}
static int native_roundtrip(void){
    uint32_t params[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};
    Device *d=NULL;
    CHECK(D3D12XboxCreateDevice(NULL,params,&IID_ID3D12Device,(void **)&d)==S_OK);
    Fence *f=NULL,*alias=NULL;
    CHECK(create_fence(d,0,(D3D12_FENCE_FLAGS)2,&IID_ID3D12Fence,(void **)&f)==E_NOTIMPL&&!f);
    CHECK(create_fence(d,7,D3D12_FENCE_FLAG_SHARED,&IID_ID3D12Fence,(void **)&f)==S_OK);
    CHECK(completed(f)==7);
    typedef const volatile uint64_t *(WINAPI *AddressFn)(Fence *);
    AddressFn address_fn=(AddressFn)f->obj.vt[12];
    const volatile uint64_t *address=address_fn(f);
    CHECK(address&&*address==7&&address_fn(f)==address);
    HANDLE handle=NULL;
    CHECK(wh_fence_export(&f->backing,&handle)==S_OK);
    CHECK(open_alias(d,handle,&alias)==S_OK);
    CHECK(CloseHandle(handle));
    CHECK(signal_fence(alias,0)==S_OK&&completed(f)==0&&*address==0);
    D3D12_RESOURCE_DESC desc={0};desc.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER;desc.Width=1048576;desc.Height=1;desc.DepthOrArraySize=desc.MipLevels=1;desc.SampleDesc.Count=1;desc.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    D3D12_HEAP_PROPERTIES heap={0};heap.Type=D3D12_HEAP_TYPE_UPLOAD;heap.CreationNodeMask=heap.VisibleNodeMask=1;
    Resource *src=NULL,*dst=NULL;
    CHECK(create_resource(d,&heap,0,&desc,D3D12_RESOURCE_STATE_GENERIC_READ,NULL,&IID_ID3D12Resource,(void **)&src)==S_OK);
    heap.Type=D3D12_HEAP_TYPE_READBACK;
    CHECK(create_resource(d,&heap,0,&desc,D3D12_RESOURCE_STATE_COPY_DEST,NULL,&IID_ID3D12Resource,(void **)&dst)==S_OK);
    D3D12_RANGE full={0,1048576},empty={0,0};uint8_t *mapped=NULL;
    CHECK(map(src,0,&empty,(void **)&mapped)==S_OK);
    for(unsigned i=0;i<1048576;i++)mapped[i]=(uint8_t)(i^(i>>8));
    unmap(src,0,&full);
    Queue *writer=NULL,*reader=NULL;Allocator *alloc=NULL;List *list=NULL;
    D3D12_COMMAND_QUEUE_DESC q={0};q.Type=D3D12_COMMAND_LIST_TYPE_COPY;
    uint32_t ld[4]={D3D12_COMMAND_LIST_TYPE_COPY,0,1,0};
    CHECK(create_queue(d,&q,&IID_ID3D12CommandQueue,(void **)&writer)==S_OK);
    CHECK(create_queue(d,&q,&IID_ID3D12CommandQueue,(void **)&reader)==S_OK);
    CHECK(create_allocator(d,q.Type,&IID_ID3D12CommandAllocator,(void **)&alloc)==S_OK);
    CHECK(create_list(d,ld,alloc,NULL,&IID_ID3D12GraphicsCommandList,(void **)&list)==S_OK);
    copy_buffer(list,dst,0,src,0,1048576);CHECK(close_list(list)==S_OK);
    List *lists[]={list};execute(writer,1,lists);
    CHECK(writer->ticket!=0);
    /* Submit independent wire batches without CPU access or full drains.
     * Each copies a disjoint 128 KiB segment; force a ring wrap and prove
     * exact intermediate ticket validation. Native queue ordering handles
     * the dependency with the first full-buffer copy. */
    uint64_t first=writer->ticket,last=first;
    for(unsigned i=0;i<6;i++){
        uint8_t body[40],reply[8];
        wh_put64(body,src->id);wh_put64(body+8,(uint64_t)i*131072);
        wh_put64(body+16,dst->id);wh_put64(body+24,(uint64_t)i*131072);
        wh_put64(body+32,131072);
        CHECK(wh_rpc_call(&d->rpc,32,body,sizeof(body),reply,sizeof(reply))==0);
        uint64_t ticket=wh_get64(reply);CHECK(ticket==last+1);last=ticket;
    }
    CHECK(fence_wait_ticket(d,last+1)==E_INVALIDARG);
    CHECK(fence_wait_ticket(d,first+2)==S_OK);
    writer->ticket=last;
    puts("V07 SUBMISSION RING PASS batches=7 wrap=1 intermediate-wait=1");
    uint64_t target=UINT64_C(0x100000001);
    HANDLE event=CreateEventW(NULL,TRUE,FALSE,NULL);CHECK(event);
    CHECK(on_completion(alias,target,event)==S_OK);
    CHECK(WaitForSingleObject(event,0)==WAIT_TIMEOUT);
    CHECK(queue_signal(writer,f,target-1)==S_OK);
    CHECK(queue_signal(writer,alias,target)==S_OK);
    uint64_t before=completed(alias);CHECK(before==0||before==target-1||before==target);
    CHECK(*address==target); /* direct load, without a completion RPC */
    release(&f->obj); /* alias must retain shared state and device */
    CHECK(WaitForSingleObject(event,10000)==WAIT_OBJECT_0);
    CHECK(CloseHandle(event));
    CHECK(queue_wait(reader,alias,target)==S_OK);
    CHECK(completed(alias)==target);
    CHECK(map(dst,0,&full,(void **)&mapped)==S_OK);
    for(unsigned i=0;i<1048576;i++)CHECK(mapped[i]==(uint8_t)(i^(i>>8)));
    unmap(dst,0,&empty);
    /* Register a dependency before its producer signals; copy and signal
     * behind it must remain blocked, even across original list reset. */
    Fence *gate=NULL,*done=NULL,*chained=NULL;
    CHECK(create_fence(d,0,D3D12_FENCE_FLAG_SHARED,&IID_ID3D12Fence,(void **)&gate)==S_OK);
    CHECK(create_fence(d,0,D3D12_FENCE_FLAG_NONE,&IID_ID3D12Fence,(void **)&done)==S_OK);
    CHECK(create_fence(d,0,D3D12_FENCE_FLAG_NONE,&IID_ID3D12Fence,(void **)&chained)==S_OK);
    CHECK(map(src,0,&empty,(void **)&mapped)==S_OK);
    for(unsigned i=0;i<1048576;i++)mapped[i]=(uint8_t)~(i^(i>>8));
    unmap(src,0,&full);
    CHECK(queue_wait(reader,gate,4)==S_OK);
    execute(reader,1,lists);
    CHECK(queue_signal(reader,done,8)==S_OK);
    CHECK(queue_wait(writer,done,8)==S_OK);
    CHECK(queue_signal(writer,chained,12)==S_OK);
    CHECK(completed(done)==0&&completed(chained)==0&&d->deferred_count==5);
    CHECK(reset_allocator(alloc)==E_FAIL);
    CHECK(reset_list(list,alloc,NULL)==S_OK);
    CHECK(close_list(list)==S_OK);
    CHECK(map(dst,0,&full,(void **)&mapped)==S_OK);
    for(unsigned i=0;i<1048576;i++)CHECK(mapped[i]==(uint8_t)(i^(i>>8)));
    unmap(dst,0,&empty);
    CHECK(signal_fence(gate,4)==S_OK);
    CHECK(completed(done)==8&&completed(chained)==12&&d->deferred_count==0);
    CHECK(reset_allocator(alloc)==S_OK);
    CHECK(map(dst,0,&full,(void **)&mapped)==S_OK);
    for(unsigned i=0;i<1048576;i++)CHECK(mapped[i]==(uint8_t)~(i^(i>>8)));
    unmap(dst,0,&empty);
    release(&gate->obj);release(&done->obj);release(&chained->obj);
    puts("V07 FUTURE QUEUE WAIT PASS copy=1048576 chained=1 immutable=1 no-early-execution=1");
    release(&list->obj);release(&alloc->obj);release(&src->obj);release(&dst->obj);
    release(&writer->obj);release(&reader->obj);release(&alias->obj);
    CHECK(release(&d->obj)==0);
    puts("V07 SHARED FENCE VULKAN PASS bytes=1048576 aliases=1 queues=2 fence64=1");
    return 0;
}
int main(int argc,char **argv){
    if(controls()||ordered_controls()||event_controls()||future_event_controls()||address_controls())return 1;
    if(argc==2&&!strcmp(argv[1],"--controls-only"))return 0;
    if(argc!=1)return 2;
    return native_roundtrip();
}
