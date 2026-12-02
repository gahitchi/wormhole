/* SPDX-License-Identifier: GPL-3.0-only */
/* Experimental Xbox base-interface transfer subset, independently implemented.
 * Slot/signature facts reviewed against pinned TuxBox; see V06D document.
 * No desktop D3D12 device or graphics execution path is used.
 */
#include "rpc-client.h"
#include "va-index.h"
#include "xmem-backing.h"
#include "fence-state.h"
#include <initguid.h>
#include <d3d12.h>
#include <stdlib.h>
#include <string.h>
#include <stdio.h>
#include <math.h>
typedef void (WINAPI *Slot)(void);
typedef struct Device Device;
typedef struct Heap Heap;
typedef struct Resource Resource;
typedef struct MemoryHeap MemoryHeap;
typedef struct Queue Queue;
typedef struct DeferredOp DeferredOp;
typedef struct { Slot *vt; volatile LONG refs; unsigned kind; Device *parent; } Obj;
enum {DEV,RES,ALLOC,LIST,QUEUE,FENCE,HEAP,ROOT,PIPELINE,MEMHEAP};
enum {FRESH,OPEN,CLOSED};
typedef void (WINAPI *Invalidate)(uint64_t,uint64_t);
typedef void (WINAPI *SetInvalidation)(Invalidate);
typedef struct { uint64_t base,bytes,token; } PagePool;
struct Device { Obj obj; WhRpc rpc; Heap *heaps; uint64_t next_descriptor; uint32_t descriptor_count; int descriptor_heaps,buffer_tables,sparse_guest,residency_enabled,texture_heaps; HMODULE xmem; SetInvalidation set_invalidation; PagePool pools[64]; uint64_t next_pool; int async_copy,async_compute,compute_enabled,xmem_writeback,xmem_access,inline_roots; WhVaIndex va_index; uint64_t next_va; WhFenceDomain fence_domain; Queue *blocked_queues; unsigned deferred_count; };
struct Resource { Obj obj; uint64_t id; D3D12_RESOURCE_DESC desc; D3D12_HEAP_PROPERTIES heap; D3D12_RESOURCE_STATES state; int placed,reserved,pageable; uint32_t residency; MemoryHeap *placed_pool; MemoryHeap **tile_refs; uint8_t *mapped; WhBacking *backing; uint64_t guest_va,pool,va; WhMapping mapping; };
struct MemoryHeap { Obj obj; uint64_t id; D3D12_HEAP_DESC desc; int tile_pool,image_heap; };
typedef struct { Obj obj; uint64_t generation; int recording; volatile LONG deferred; D3D12_COMMAND_LIST_TYPE type; } Allocator;
struct Queue { Obj obj; D3D12_COMMAND_LIST_TYPE type; uint64_t ticket; DeferredOp *head,*tail; Queue *blocked_next; };
/* Serializes scheduler entry points. Native RPC already serializes the
 * host session; no lock is held while waiting for an unknown future signal. */
static SRWLOCK scheduler_lock=SRWLOCK_INIT;
enum { VIEW_EMPTY, VIEW_CBV, VIEW_SRV, VIEW_UAV, VIEW_SAMPLER, VIEW_RTV };
typedef struct {
    Resource *resource; unsigned kind;
    union { D3D12_CONSTANT_BUFFER_VIEW_DESC cbv; D3D12_SHADER_RESOURCE_VIEW_DESC srv;
        D3D12_UNORDERED_ACCESS_VIEW_DESC uav; D3D12_SAMPLER_DESC sampler; } data;
} Descriptor;
struct Heap { Obj obj; Heap *next; D3D12_DESCRIPTOR_HEAP_DESC desc; uint64_t base; Descriptor slots[]; };
#define WH_DESCRIPTOR_MAX 65536u
#define WH_DESCRIPTOR_TOTAL 262144u
#define WH_DESCRIPTOR_GPU_TAG UINT64_C(0x1000000000000000)
typedef struct { Obj obj; size_t len; int compute,inline_abi; uint32_t layout[32]; uint8_t bytes[]; } Root;
typedef struct { Obj obj; uint64_t id; Root *root; int compute; DXGI_FORMAT format; } Pipeline;
typedef struct { Resource *image,*buffer; Pipeline *pipeline; uint64_t words[6]; D3D12_RESOURCE_STATES before,after; } ImageOp;
typedef struct { Resource *src,*dst; uint64_t so,doff,n; } Copy;
typedef struct { uint32_t values[32],mask; Resource *views[32]; uint64_t offsets[32],table_handle; Resource *table_backing; } RootArgs;
typedef struct { Pipeline *pipeline; Resource *uav; uint64_t offset; RootArgs args; } ComputeDispatch;
typedef struct { Obj obj; Allocator *allocator; uint64_t generation; int phase; HRESULT error; unsigned count; Copy copies[64]; unsigned image_count; ImageOp images[64]; Root *root,*compute_root; Heap *bound_heaps[2]; Pipeline *pipeline; Resource *target; D3D12_VIEWPORT viewport; RECT scissor; UINT topology,mask; uint32_t constants[4]; int has_viewport,has_scissor; Resource *uav; uint64_t uav_offset; RootArgs args; unsigned dispatch_count,dispatch_capacity; ComputeDispatch *dispatches; unsigned ordered_count; uint8_t ordered[192]; } List;
typedef struct { Obj obj; WhFence backing; } Fence;
static Slot dev_vt[160],res_vt[32],alloc_vt[16],list_vt[149],queue_vt[64],fence_vt[16],heap_vt[16],root_vt[8],pipeline_vt[14],memory_heap_vt[11];
static INIT_ONCE tables_once=INIT_ONCE_STATIC_INIT;
static volatile LONG debug_flags;
/* Process lifetime guest VA configuration; independent implementation of
 * the reviewed TuxBox export contract (6e2c5dab). 0: unused, 1: implicit,
 * otherwise the exclusive configured upper address. Serialize transitions
 * and reads; no graphics allocations occur in this metadata call. */
static SRWLOCK vm_lock=SRWLOCK_INIT;
static uint64_t vm_limit;
static uint32_t vm_preserve;
#define WH_VM_START UINT64_C(0x80000000)
static uint64_t vm_address_limit(uint32_t entries){
    uint64_t bytes=(entries?((uint64_t)entries<<22):UINT64_C(20971520));
    uint64_t limit=(bytes/2056u/8u)*UINT64_C(134217728);
    return limit>UINT64_C(0x10000000000)?UINT64_C(0x10000000000):limit;
}
static void vm_device_created(void){
    AcquireSRWLockExclusive(&vm_lock);
    if(!vm_limit)vm_limit=1;
    ReleaseSRWLockExclusive(&vm_lock);
}
static int vm_range_fits(uint64_t address,uint64_t size){
    if(size>UINT64_MAX-address)return 0;
    AcquireSRWLockShared(&vm_lock);
    uint64_t upper=vm_limit;
    ReleaseSRWLockShared(&vm_lock);
    /* XMem may legitimately allocate below the advertised window. */
    return upper<=1||address+size<=upper;
}
uint32_t WINAPI wh_framebuffer_preserve_bytes(void){
    AcquireSRWLockShared(&vm_lock);
    uint32_t bytes=vm_preserve;
    ReleaseSRWLockShared(&vm_lock);
    return bytes;
}
HRESULT WINAPI wh_configure_virtual_memory(void *record){
    if(!record)return E_INVALIDARG;
    uint8_t *p=record;
    uint32_t flags,entries,preserve;
    memcpy(&flags,p,4);
    if(flags&~1u)return E_INVALIDARG;
    memcpy(&entries,p+4,4);
    if(entries>33)return E_INVALIDARG;
    memcpy(&preserve,p+8,4);
    AcquireSRWLockExclusive(&vm_lock);
    vm_preserve=preserve;
    HRESULT hr=E_FAIL;
    uint64_t upper=0;
    if(vm_limit==1)upper=vm_address_limit(0);
    else if(vm_limit)upper=vm_limit;
    else if(!preserve){
        upper=vm_address_limit(entries);
        vm_limit=upper;
        hr=(HRESULT)0x10000000;
    }
    uint64_t start=upper?WH_VM_START:0;
    memcpy(p+16,&start,8);memcpy(p+24,&upper,8);
    ReleaseSRWLockExclusive(&vm_lock);
    return hr;
}
/* XMem exposes one process-wide callback. Keep it registered until the
 * last participating device is destroyed. Callback uses a separate lock. */
static SRWLOCK subscription_lock=SRWLOCK_INIT;
static unsigned subscriptions;
static void subscribe_backing(Device *d){
    AcquireSRWLockExclusive(&subscription_lock);
    if(!subscriptions++)d->set_invalidation(wh_mapping_invalidate);
    ReleaseSRWLockExclusive(&subscription_lock);
}
static void unsubscribe_backing(Device *d){
    AcquireSRWLockExclusive(&subscription_lock);
    if(subscriptions&&!--subscriptions)d->set_invalidation(NULL);
    ReleaseSRWLockExclusive(&subscription_lock);
}
static int pool_live(Device *d,uint64_t token){
    for(unsigned i=0;i<64;i++)if(d->pools[i].token==token)return 1;
    return 0;
}
static int backing_live(Resource *r){
    return !r->backing||(wh_mapping_live(&r->mapping)&&pool_live(r->obj.parent,r->pool));
}
static int equal(const GUID *a,const GUID *b){return a&&b&&memcmp(a,b,sizeof(*a))==0;}
static void fatal(const char *msg){
    fprintf(stderr,"Wormhole native experimental ABI: %s\n",msg);fflush(stderr);
    TerminateProcess(GetCurrentProcess(),0xe001);abort();
}
// On x86-64 all COM methods receive their object as the first argument.
 // A missing method must terminate rather than return a fabricated HRESULT.
static void unsupported_at(const Obj *o,unsigned slot){
    static const char *const names[]={"Device","Resource","Allocator","GraphicsCommandList","Queue","Fence","DescriptorHeap","RootSignature","PipelineState","Heap"};
    const char *name=o&&o->kind<sizeof(names)/sizeof(names[0])?names[o->kind]:"unknown";
    fprintf(stderr,"WORMHOLE_NATIVE_UNSUPPORTED interface=%s slot=%u\n",name,slot);
    fatal("unsupported Xbox vtable slot");
}
#define WH_SLOTS(X) \
    X(0) X(1) X(2) X(3) X(4) X(5) X(6) X(7) \
    X(8) X(9) X(10) X(11) X(12) X(13) X(14) X(15) \
    X(16) X(17) X(18) X(19) X(20) X(21) X(22) X(23) \
    X(24) X(25) X(26) X(27) X(28) X(29) X(30) X(31) \
    X(32) X(33) X(34) X(35) X(36) X(37) X(38) X(39) \
    X(40) X(41) X(42) X(43) X(44) X(45) X(46) X(47) \
    X(48) X(49) X(50) X(51) X(52) X(53) X(54) X(55) \
    X(56) X(57) X(58) X(59) X(60) X(61) X(62) X(63) \
    X(64) X(65) X(66) X(67) X(68) X(69) X(70) X(71) \
    X(72) X(73) X(74) X(75) X(76) X(77) X(78) X(79) \
    X(80) X(81) X(82) X(83) X(84) X(85) X(86) X(87) \
    X(88) X(89) X(90) X(91) X(92) X(93) X(94) X(95) \
    X(96) X(97) X(98) X(99) X(100) X(101) X(102) X(103) \
    X(104) X(105) X(106) X(107) X(108) X(109) X(110) X(111) \
    X(112) X(113) X(114) X(115) X(116) X(117) X(118) X(119) \
    X(120) X(121) X(122) X(123) X(124) X(125) X(126) X(127) \
    X(128) X(129) X(130) X(131) X(132) X(133) X(134) X(135) \
    X(136) X(137) X(138) X(139) X(140) X(141) X(142) X(143) \
    X(144) X(145) X(146) X(147) X(148) X(149) X(150) X(151) \
    X(152) X(153) X(154) X(155) X(156) X(157) X(158) X(159)
#define WH_STUB(n) static void WINAPI unsupported_##n(Obj *o){unsupported_at(o,n);}
WH_SLOTS(WH_STUB)
#undef WH_STUB
#define WH_ENTRY(n) (Slot)unsupported_##n,
static const Slot unsupported_slots[]={WH_SLOTS(WH_ENTRY)};
#undef WH_ENTRY
#undef WH_SLOTS
static HRESULT status(int32_t s){return s==0?S_OK:s==-1?E_INVALIDARG:s==-2?E_OUTOFMEMORY:s==-5?E_NOTIMPL:E_FAIL;}
static ULONG WINAPI addref(Obj *o){LONG n=InterlockedIncrement(&o->refs);if(n<=1)fatal("invalid reference count");return (ULONG)n;}
static ULONG WINAPI release(Obj *o);
static void clear_args(RootArgs *a){for(unsigned i=0;i<32;i++)if(a->views[i])release(&a->views[i]->obj);if(a->table_backing)release(&a->table_backing->obj);memset(a,0,sizeof(*a));}
static void clear_list(List *l){
    for(unsigned i=0;i<2;i++){if(l->bound_heaps[i])release(&l->bound_heaps[i]->obj);l->bound_heaps[i]=NULL;}
    for(unsigned i=0;i<l->count;i++){release(&l->copies[i].src->obj);release(&l->copies[i].dst->obj);}
    l->count=0;
    for(unsigned i=0;i<l->image_count;i++){release(&l->images[i].image->obj);if(l->images[i].buffer)release(&l->images[i].buffer->obj);if(l->images[i].pipeline)release(&l->images[i].pipeline->obj);}
    l->image_count=0;
    if(l->root)release(&l->root->obj);if(l->pipeline)release(&l->pipeline->obj);if(l->target)release(&l->target->obj);
    if(l->compute_root)release(&l->compute_root->obj);l->compute_root=NULL;
    if(l->uav)release(&l->uav->obj);l->uav=NULL;
    clear_args(&l->args);
    for(unsigned i=0;i<l->dispatch_count;i++){release(&l->dispatches[i].pipeline->obj);if(l->dispatches[i].uav)release(&l->dispatches[i].uav->obj);clear_args(&l->dispatches[i].args);}
    l->dispatch_count=0;l->ordered_count=0;
    l->root=NULL;l->pipeline=NULL;l->target=NULL;l->mask=0;l->topology=0;l->has_viewport=l->has_scissor=0;
}
static void init_obj(Obj *o,Slot *vt,unsigned kind,Device *parent){
    o->vt=vt;o->refs=1;o->kind=kind;o->parent=parent;
    if(parent)addref(&parent->obj);
}
static ULONG WINAPI release(Obj *o){
    LONG n=InterlockedDecrement(&o->refs);if(n<0)fatal("reference count underflow");if(n)return (ULONG)n;
    Device *parent=o->parent;
    switch(o->kind){
    case DEV:{Device *d=(Device *)o;if(d->va_index.count)fatal("live VA resources at device destruction");wh_va_clear(&d->va_index);if(wh_rpc_call(&d->rpc,2,NULL,0,NULL,0))fatal("native session close failed");wh_rpc_disconnect(&d->rpc);if(d->xmem){unsubscribe_backing(d);FreeLibrary(d->xmem);}break;}
    case RES:{Resource *r=(Resource *)o;if(r->va&&!wh_va_remove(&parent->va_index,r->va,r))fatal("VA resource missing");if(r->mapped)fatal("release of mapped resource");uint8_t b[8];wh_put64(b,r->id);if(wh_rpc_call(&parent->rpc,r->reserved?47:r->placed?28:r->desc.Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D?22:15,b,8,NULL,0))fatal("resource destruction failed");if(r->backing){wh_mapping_detach(&r->mapping);wh_backing_release(r->backing);free(r->backing);}if(r->reserved){for(uint64_t i=0;i<r->desc.Width/WH_PAGE;i++)if(r->tile_refs[i])release(&r->tile_refs[i]->obj);free(r->tile_refs);}if(r->placed_pool)release(&r->placed_pool->obj);break;}
    case HEAP:{Heap *h=(Heap *)o;Heap **link=&parent->heaps;while(*link&&*link!=h)link=&(*link)->next;if(!*link)fatal("descriptor heap missing");*link=h->next;for(unsigned i=0;i<h->desc.NumDescriptors;i++)if(h->slots[i].resource)release(&h->slots[i].resource->obj);parent->descriptor_count-=h->desc.NumDescriptors;break;}
    case MEMHEAP:{MemoryHeap *h=(MemoryHeap *)o;uint8_t b[8];wh_put64(b,h->id);if(wh_rpc_call(&parent->rpc,h->image_heap?55:h->tile_pool?50:26,b,8,NULL,0))fatal("memory heap destruction failed");break;}
    case FENCE:wh_fence_destroy(&((Fence *)o)->backing);break;
    case ROOT:break;
    case PIPELINE:{Pipeline *p=(Pipeline *)o;uint8_t b[8];wh_put64(b,p->id);if(wh_rpc_call(&parent->rpc,p->compute?37:24,b,8,NULL,0))fatal("pipeline destruction failed");release(&p->root->obj);break;}
    case LIST:{List *l=(List *)o;if(l->phase==OPEN)l->allocator->recording=0;clear_list(l);free(l->dispatches);release(&l->allocator->obj);break;}
    default:break;
    }
    free(o);if(parent)release(&parent->obj);return 0;
}
static int supports(Obj *o,const GUID *iid){
    if(equal(iid,&IID_IUnknown)||equal(iid,&IID_ID3D12Object))return 1;
    if(o->kind!=DEV&&equal(iid,&IID_ID3D12DeviceChild))return 1;
    if(o->kind!=DEV&&o->kind!=LIST&&o->kind!=ROOT&&equal(iid,&IID_ID3D12Pageable))return 1;
    switch(o->kind){
    case DEV:return equal(iid,&IID_ID3D12Device);
    case RES:return equal(iid,&IID_ID3D12Resource);
    case ALLOC:return equal(iid,&IID_ID3D12CommandAllocator);
    case LIST:return equal(iid,&IID_ID3D12GraphicsCommandList)||equal(iid,&IID_ID3D12CommandList);
    case QUEUE:return equal(iid,&IID_ID3D12CommandQueue);
    case FENCE:return equal(iid,&IID_ID3D12Fence);
    case HEAP:return equal(iid,&IID_ID3D12DescriptorHeap);
    case MEMHEAP:return equal(iid,&IID_ID3D12Heap);
    case ROOT:return equal(iid,&IID_ID3D12RootSignature);
    case PIPELINE:return equal(iid,&IID_ID3D12PipelineState);
    default:return 0;
    }
}
static HRESULT WINAPI query(Obj *o,const GUID *iid,void **out){
    if(!out)return E_POINTER;
    *out=NULL;
    if(!iid)return E_POINTER;
    if(!supports(o,iid))return E_NOINTERFACE;
    addref(o);*out=o;return S_OK;
}
static HRESULT WINAPI get_private(Obj *o,const GUID *g,UINT *n,void *data){(void)o;(void)g;(void)n;(void)data;return E_NOTIMPL;}
static HRESULT WINAPI set_private(Obj *o,const GUID *g,UINT n,const void *data){(void)o;(void)g;(void)n;(void)data;return E_NOTIMPL;}
static HRESULT WINAPI set_interface(Obj *o,const GUID *g,const void *p){(void)o;(void)g;(void)p;return E_NOTIMPL;}
static HRESULT WINAPI set_name(Obj *o,const WCHAR *s){(void)o;(void)s;return E_NOTIMPL;}
static HRESULT WINAPI get_device(Obj *o,const GUID *iid,void **out){return query(&o->parent->obj,iid,out);}
static HRESULT check_output(const GUID *iid,const GUID *expected,void **out){
    if(!out)return E_POINTER;
    *out=NULL;if(!iid)return E_POINTER;
    return equal(iid,expected)?S_OK:E_NOINTERFACE;
}
static int range(const Resource *r,uint64_t offset,uint64_t n){return n>0&&offset<=r->desc.Width&&n<=r->desc.Width-offset;}
static uint64_t runtime_resource_limit(void){
    const char *s=getenv("WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB");
    if(!s||!*s)return 16u*1024u*1024u;
    char *end=NULL;unsigned long mib=strtoul(s,&end,10);
    if(*end||mib<64||mib>8192)return 16u*1024u*1024u;
    return (uint64_t)(mib<1024?mib:1024)*1024*1024;
}
static int default_buffer_desc(const D3D12_RESOURCE_DESC *desc){
    return desc&&desc->Dimension==D3D12_RESOURCE_DIMENSION_BUFFER&&(!desc->Alignment||desc->Alignment==65536)&&
        desc->Width&&desc->Width%4==0&&desc->Width<=runtime_resource_limit()&&desc->Height==1&&desc->DepthOrArraySize==1&&
        desc->MipLevels==1&&desc->Format==DXGI_FORMAT_UNKNOWN&&desc->SampleDesc.Count==1&&!desc->SampleDesc.Quality&&
        desc->Layout==D3D12_TEXTURE_LAYOUT_ROW_MAJOR&&desc->Flags==D3D12_RESOURCE_FLAG_NONE;
}
// The same buffer shape and virtual address rules apply to committed and
// placed UAV resources. The guest address is not a native Vulkan pointer.
static int shader_buffer_desc(const Device *d,const D3D12_RESOURCE_DESC *desc){
    if(!desc)return 0;
    D3D12_RESOURCE_DESC shape=*desc;
    if(shape.Flags==D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS&&d->compute_enabled)shape.Flags=D3D12_RESOURCE_FLAG_NONE;
    return default_buffer_desc(&shape);
}
static int can_assign_va(Device *d,const D3D12_RESOURCE_DESC *desc){
    if(desc->Flags!=D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS&&!d->inline_roots)return 1;
    return d->compute_enabled&&desc->Width<=runtime_resource_limit()&&vm_range_fits(d->next_va,(desc->Width+65535)&~UINT64_C(65535))&&wh_va_reserve(&d->va_index);
}
static void assign_va(Device *d,Resource *r){
    if(r->desc.Flags!=D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS&&!d->inline_roots)return;
    r->va=d->next_va;d->next_va+=(r->desc.Width+65535)&~UINT64_C(65535);
    if(!wh_va_append(&d->va_index,r->va,r->desc.Width,r))fatal("VA index publication failed");
}
static unsigned color_texel(DXGI_FORMAT format);
static int texture_alignment(const D3D12_RESOURCE_DESC *desc){
    return !desc->Alignment||desc->Alignment==65536;
}
/* Native images track initialization separately from guest state, so
 * explicit COMMON transitions do not claim that discarded contents exist. */
static int texture_state(D3D12_RESOURCE_STATES state,int target){
    return state==D3D12_RESOURCE_STATE_COMMON||state==D3D12_RESOURCE_STATE_COPY_DEST||
        state==D3D12_RESOURCE_STATE_COPY_SOURCE||(target&&state==D3D12_RESOURCE_STATE_RENDER_TARGET);
}
static int texture_flags(D3D12_RESOURCE_FLAGS flags){
    const unsigned supported=D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET|D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS|D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE;
    return !((unsigned)flags&~supported)&&flags!=D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE;
}
static void texture_wire(uint8_t *b,const D3D12_RESOURCE_DESC *desc){
    wh_put32(b,(uint32_t)desc->Width);wh_put32(b+4,desc->Height);wh_put32(b+8,(uint32_t)desc->Format);wh_put32(b+12,(uint32_t)desc->Flags);
}
static int texture_desc(const D3D12_RESOURCE_DESC *desc){
    return desc&&desc->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D&&texture_alignment(desc)&&desc->Width&&desc->Width<=16384&&desc->Height&&desc->Height<=16384&&desc->DepthOrArraySize==1&&desc->MipLevels==1&&color_texel(desc->Format)&&desc->SampleDesc.Count==1&&!desc->SampleDesc.Quality&&desc->Layout==D3D12_TEXTURE_LAYOUT_UNKNOWN&&texture_flags(desc->Flags);
}
/* Slot 25 is a metadata query, not memory reservation. Keep a real
 * native requirements result even when a later allocation would exceed
 * the configured memory budget. Creation still enforces the budgets. */
static void allocation_rejected(const char *reason,UINT visible,UINT index,const D3D12_RESOURCE_DESC *desc,int32_t rpc){
    if(desc)fprintf(stderr,"V07 ALLOCATION_REJECT reason=%s visible=%u index=%u dim=%u width=%llu height=%u depth=%u mips=%u format=%u alignment=%llu samples=%u quality=%u layout=%u flags=0x%x rpc=%ld\n",
        reason,visible,index,(unsigned)desc->Dimension,(unsigned long long)desc->Width,desc->Height,(unsigned)desc->DepthOrArraySize,(unsigned)desc->MipLevels,(unsigned)desc->Format,(unsigned long long)desc->Alignment,desc->SampleDesc.Count,desc->SampleDesc.Quality,(unsigned)desc->Layout,(unsigned)desc->Flags,(long)rpc);
    else fprintf(stderr,"V07 ALLOCATION_REJECT reason=%s visible=%u count=%u rpc=%ld\n",reason,visible,index,(long)rpc);
}
/* Xbox slot 25 places the aggregate result pointer before the device. */
static D3D12_RESOURCE_ALLOCATION_INFO * WINAPI allocation_info(D3D12_RESOURCE_ALLOCATION_INFO *out,Device *d,UINT visible,UINT count,const D3D12_RESOURCE_DESC *descs){
    if(!out)return NULL;
    *out=(D3D12_RESOURCE_ALLOCATION_INFO){UINT64_MAX,0};
    if(!d||visible>1||!count||count>256||!descs){allocation_rejected("arguments",visible,count,NULL,0);return out;}
    uint64_t total=0,maximum=65536;
    for(UINT i=0;i<count;i++){
        uint64_t reserved,alignment=65536;
        if(shader_buffer_desc(d,&descs[i]))reserved=(descs[i].Width+65535)&~UINT64_C(65535);
        else if(texture_desc(&descs[i])){
            uint8_t b[16],result[16];texture_wire(b,&descs[i]);
            /* Requirements do not need a placed-heap feature flag. The
               host uses the same native image description as creation. */
            int32_t rc=wh_rpc_call(&d->rpc,53,b,sizeof(b),result,16);
            if(rc){allocation_rejected("native_requirements",visible,i,&descs[i],rc);return out;}
            reserved=wh_get64(result);alignment=wh_get64(result+8);
            uint64_t minimum=descs[i].Width*descs[i].Height*color_texel(descs[i].Format);
            if(reserved<minimum||alignment<65536||reserved%65536){
                allocation_rejected("native_extent",visible,i,&descs[i],0);return out;
            }
        }else{allocation_rejected("unsupported_descriptor",visible,i,&descs[i],0);return out;}
        if(!reserved||!alignment||(alignment&(alignment-1))||reserved%alignment||total>UINT64_MAX-(alignment-1)){
            allocation_rejected("alignment_or_overflow",visible,i,&descs[i],0);return out;
        }
        total=(total+alignment-1)&~(alignment-1);if(alignment>maximum)maximum=alignment;
        if(reserved>UINT64_MAX-total){allocation_rejected("size_overflow",visible,i,&descs[i],0);return out;}
        total+=reserved;
    }
    if(total>UINT64_MAX-(maximum-1)){allocation_rejected("aggregate_overflow",visible,count,NULL,0);return out;}
    total=(total+maximum-1)&~(maximum-1);
    *out=(D3D12_RESOURCE_ALLOCATION_INFO){total,maximum};
    if(getenv("WORMHOLE_NATIVE_ALLOCATION_TRACE"))fprintf(stderr,"V07 ALLOCATION_INFO count=%u size=%llu alignment=%llu\n",count,(unsigned long long)total,(unsigned long long)maximum);
    return out;
}
static unsigned color_texel(DXGI_FORMAT format){
    switch(format){
    case DXGI_FORMAT_R16G16B16A16_FLOAT:return 8;
    case DXGI_FORMAT_R10G10B10A2_UNORM:case DXGI_FORMAT_R8G8B8A8_UNORM:case DXGI_FORMAT_R8G8B8A8_UNORM_SRGB:
    case DXGI_FORMAT_B8G8R8A8_UNORM:case DXGI_FORMAT_B8G8R8A8_UNORM_SRGB:return 4;
    default:return 0;
    }
}
static HRESULT WINAPI create_resource(Device *d,const D3D12_HEAP_PROPERTIES *heap,D3D12_HEAP_FLAGS flags,
    const D3D12_RESOURCE_DESC *desc,D3D12_RESOURCE_STATES state,const D3D12_CLEAR_VALUE *clear,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12Resource,out);if(FAILED(hr))return hr;
    if(!heap||!desc)return E_INVALIDARG;
    if(desc->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D){
        int target=(desc->Flags&D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET)!=0;
        if(clear&&(!target||clear->Format!=desc->Format))return E_INVALIDARG;
        if(flags!=D3D12_HEAP_FLAG_NONE||heap->Type!=D3D12_HEAP_TYPE_DEFAULT||
           heap->CPUPageProperty!=D3D12_CPU_PAGE_PROPERTY_UNKNOWN||heap->MemoryPoolPreference!=D3D12_MEMORY_POOL_UNKNOWN||
           heap->CreationNodeMask>1||heap->VisibleNodeMask>1||!texture_alignment(desc)||!desc->Width||desc->Width>16384||
           !desc->Height||desc->Height>16384||desc->DepthOrArraySize!=1||desc->MipLevels!=1||
           !color_texel(desc->Format)||desc->SampleDesc.Count!=1||desc->SampleDesc.Quality||
           desc->Layout!=D3D12_TEXTURE_LAYOUT_UNKNOWN||!texture_flags(desc->Flags)||
           !texture_state(state,target))return E_NOTIMPL;
        Resource *r=calloc(1,sizeof(*r));if(!r)return E_OUTOFMEMORY;
        uint8_t b[16],result[8];texture_wire(b,desc);
        hr=status(wh_rpc_call(&d->rpc,20,b,sizeof(b),result,8));if(FAILED(hr)){free(r);return hr;}
        init_obj(&r->obj,res_vt,RES,d);r->id=wh_get64(result);r->desc=*desc;r->heap=*heap;r->state=state;*out=r;return S_OK;
    }
    if(heap->Type==D3D12_HEAP_TYPE_DEFAULT){
        if(!shader_buffer_desc(d,desc))return E_NOTIMPL;
        if(!can_assign_va(d,desc))return E_OUTOFMEMORY;
        if(flags!=D3D12_HEAP_FLAG_NONE||clear||heap->CPUPageProperty!=D3D12_CPU_PAGE_PROPERTY_UNKNOWN||
           heap->MemoryPoolPreference!=D3D12_MEMORY_POOL_UNKNOWN||heap->CreationNodeMask>1||heap->VisibleNodeMask>1||
           state!=D3D12_RESOURCE_STATE_COMMON)return E_NOTIMPL;
        Resource *r=calloc(1,sizeof(*r));if(!r)return E_OUTOFMEMORY;
        uint8_t b[8],result[8];wh_put64(b,desc->Width);
        hr=status(wh_rpc_call(&d->rpc,29,b,8,result,8));if(FAILED(hr)){free(r);return hr;}
        init_obj(&r->obj,res_vt,RES,d);r->id=wh_get64(result);r->placed=1;r->desc=*desc;r->heap=*heap;r->state=state;
        assign_va(d,r);
        *out=r;return S_OK;
    }
    if(flags!=D3D12_HEAP_FLAG_NONE||clear||heap->CPUPageProperty!=D3D12_CPU_PAGE_PROPERTY_UNKNOWN||
       heap->MemoryPoolPreference!=D3D12_MEMORY_POOL_UNKNOWN||heap->CreationNodeMask>1||heap->VisibleNodeMask>1||
       desc->Dimension!=D3D12_RESOURCE_DIMENSION_BUFFER||desc->Alignment!=0||desc->Width==0||desc->Width%4||
       desc->Width>runtime_resource_limit()||desc->Height!=1||desc->DepthOrArraySize!=1||desc->MipLevels!=1||
       desc->Format!=DXGI_FORMAT_UNKNOWN||desc->SampleDesc.Count!=1||desc->SampleDesc.Quality!=0||
       desc->Layout!=D3D12_TEXTURE_LAYOUT_ROW_MAJOR||desc->Flags!=D3D12_RESOURCE_FLAG_NONE)return E_NOTIMPL;
    if(!((heap->Type==D3D12_HEAP_TYPE_UPLOAD&&state==D3D12_RESOURCE_STATE_GENERIC_READ)||
         (heap->Type==D3D12_HEAP_TYPE_READBACK&&state==D3D12_RESOURCE_STATE_COPY_DEST)))return E_NOTIMPL;
    Resource *r=calloc(1,sizeof(*r));if(!r)return E_OUTOFMEMORY;
    uint8_t b[8],result[8];wh_put64(b,desc->Width);
    hr=status(wh_rpc_call(&d->rpc,10,b,8,result,8));if(FAILED(hr)){free(r);return hr;}
    init_obj(&r->obj,res_vt,RES,d);r->id=wh_get64(result);r->desc=*desc;r->heap=*heap;r->state=state;r->pageable=d->residency_enabled;r->residency=1;*out=r;return S_OK;
}
static uint64_t WINAPI gpu_address(Resource *r){if(!r->va)fatal("GPU VA unavailable for resource profile");return r->va;}
static HRESULT WINAPI map(Resource *r,UINT sub,const D3D12_RANGE *read,void **out){
    if(!out)return E_POINTER;
    *out=NULL;
    if(sub!=0||r->mapped||(r->pageable&&!r->residency)||r->reserved||r->placed||r->backing||r->desc.Dimension!=D3D12_RESOURCE_DIMENSION_BUFFER)return E_INVALIDARG;
    SIZE_T begin=read?read->Begin:0,end=read?read->End:(SIZE_T)r->desc.Width;
    if(begin>end||end>r->desc.Width)return E_INVALIDARG;
    uint8_t *bytes=calloc(1,(size_t)r->desc.Width);if(!bytes)return E_OUTOFMEMORY;
    for(SIZE_T pos=begin;pos<end;){
        SIZE_T n=end-pos;if(n>16u*1024u*1024u)n=16u*1024u*1024u;
        uint8_t b[20];wh_put64(b,r->id);wh_put64(b+8,pos);wh_put32(b+16,(uint32_t)n);
        HRESULT hr=status(wh_rpc_call(&r->obj.parent->rpc,12,b,20,bytes+pos,n));
        if(FAILED(hr)){free(bytes);return hr;}pos+=n;
    }
    r->mapped=bytes;*out=bytes;return S_OK;
}
static void WINAPI unmap(Resource *r,UINT sub,const D3D12_RANGE *written){
    SIZE_T begin=written?written->Begin:0,end=written?written->End:(SIZE_T)r->desc.Width;
    if(sub||!r->mapped||begin>end||end>r->desc.Width)fatal("invalid Unmap");
    if(end>begin){
        if(r->heap.Type!=D3D12_HEAP_TYPE_UPLOAD)fatal("write to readback resource");
        size_t capacity=end-begin;if(capacity>16u*1024u*1024u)capacity=16u*1024u*1024u;
        for(SIZE_T pos=begin;pos<end;){
            size_t n=end-pos;if(n>capacity)n=capacity;
            int32_t rc=wh_rpc_upload(&r->obj.parent->rpc,r->id,pos,r->mapped+pos,n);
            if(rc)fatal("native upload failed");
            pos+=n;
        }
    }
    free(r->mapped);r->mapped=NULL;
}
static D3D12_RESOURCE_DESC * WINAPI resource_desc(Resource *r,D3D12_RESOURCE_DESC *out){
    if(!out)fatal("null resource description");
    *out=r->desc;return out;
}
static HRESULT WINAPI heap_props(Resource *r,D3D12_HEAP_PROPERTIES *out,D3D12_HEAP_FLAGS *flags){
    if(r->reserved)return E_INVALIDARG;
    if(out)*out=r->heap;
    if(flags)*flags=D3D12_HEAP_FLAG_NONE;
    return S_OK;
}
static HRESULT WINAPI create_queue(Device *d,const D3D12_COMMAND_QUEUE_DESC *desc,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12CommandQueue,out);if(FAILED(hr))return hr;
    if(!desc)return E_INVALIDARG;
    if((desc->Type!=D3D12_COMMAND_LIST_TYPE_COPY&&desc->Type!=D3D12_COMMAND_LIST_TYPE_DIRECT&&!(d->compute_enabled&&desc->Type==D3D12_COMMAND_LIST_TYPE_COMPUTE))||desc->Priority!=0||desc->Flags!=D3D12_COMMAND_QUEUE_FLAG_NONE||desc->NodeMask>1)return E_NOTIMPL;
    Queue *q=calloc(1,sizeof(*q));if(!q)return E_OUTOFMEMORY;
    init_obj(&q->obj,queue_vt,QUEUE,d);q->type=desc->Type;*out=q;return S_OK;
}
static HRESULT WINAPI create_allocator(Device *d,D3D12_COMMAND_LIST_TYPE type,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12CommandAllocator,out);if(FAILED(hr))return hr;
    if(type!=D3D12_COMMAND_LIST_TYPE_COPY&&type!=D3D12_COMMAND_LIST_TYPE_DIRECT&&!(d->compute_enabled&&type==D3D12_COMMAND_LIST_TYPE_COMPUTE))return E_NOTIMPL;
    Allocator *a=calloc(1,sizeof(*a));if(!a)return E_OUTOFMEMORY;
    init_obj(&a->obj,alloc_vt,ALLOC,d);a->generation=1;a->type=type;*out=a;return S_OK;
}
static HRESULT WINAPI reset_allocator(Allocator *a){
    if(a->recording||InterlockedCompareExchange(&a->deferred,0,0)||a->generation==UINT64_MAX)return E_FAIL;
    a->generation++;return S_OK;
}
static int child(const Obj *o,const Device *d,unsigned kind){return o&&o->kind==kind&&o->parent==d;}
static int resource_resident(const Resource *r){return !r->pageable||r->residency!=0;}
static HRESULT change_residency(Device *d,UINT count,Obj *const *objects,int make){
    if(!count)return S_OK;
    if(!d->residency_enabled)return E_NOTIMPL;
    if(count>64||!objects)return E_INVALIDARG;
    uint8_t b[4+64*8];wh_put32(b,make?1:0);
    for(UINT i=0;i<count;i++){
        Obj *o=objects[i];if(!child(o,d,RES))return E_INVALIDARG;
        Resource *r=(Resource *)o;if(!r->pageable||r->mapped||(!make&&!r->residency)||(make&&r->residency==UINT32_MAX))return E_INVALIDARG;
        for(UINT j=0;j<i;j++)if(objects[j]==o)return E_INVALIDARG;
        wh_put64(b+4+8*i,r->id);
    }
    HRESULT hr=status(wh_rpc_call(&d->rpc,52,b,4+8*count,NULL,0));
    if(SUCCEEDED(hr))for(UINT i=0;i<count;i++){Resource *r=(Resource *)objects[i];if(make)r->residency++;else r->residency--;}
    return hr;
}
static HRESULT WINAPI make_resident(Device *d,UINT count,Obj *const *objects){return change_residency(d,count,objects,1);}
static HRESULT WINAPI evict(Device *d,UINT count,Obj *const *objects){return change_residency(d,count,objects,0);}
static HRESULT WINAPI create_memory_heap(Device *d,const D3D12_HEAP_DESC *desc,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12Heap,out);if(FAILED(hr))return hr;
    if(!desc)return E_INVALIDARG;
    const D3D12_HEAP_PROPERTIES *p=&desc->Properties;
    if(!desc->SizeInBytes||desc->SizeInBytes%65536||desc->SizeInBytes>runtime_resource_limit())return E_INVALIDARG;
    int image_heap=d->texture_heaps&&(desc->Flags==D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES||desc->Flags==D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES);
    if((desc->Alignment&&desc->Alignment!=65536)||(!image_heap&&desc->Flags!=D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS)||
       p->Type!=D3D12_HEAP_TYPE_DEFAULT||p->CPUPageProperty!=D3D12_CPU_PAGE_PROPERTY_UNKNOWN||
       p->MemoryPoolPreference!=D3D12_MEMORY_POOL_UNKNOWN||p->CreationNodeMask>1||p->VisibleNodeMask>1)return E_NOTIMPL;
    MemoryHeap *h=calloc(1,sizeof(*h));if(!h)return E_OUTOFMEMORY;
    uint8_t b[16],result[8];wh_put64(b,desc->SizeInBytes);
    h->image_heap=image_heap;h->tile_pool=d->sparse_guest&&!image_heap;
    if(h->image_heap)hr=status(wh_rpc_call(&d->rpc,54,b,8,result,8));
    else if(h->tile_pool){
        wh_put64(b,0);wh_put64(b+8,desc->SizeInBytes);
        hr=status(wh_rpc_call(&d->rpc,48,b,16,result,8));
    }else hr=status(wh_rpc_call(&d->rpc,25,b,8,result,8));
    if(FAILED(hr)){free(h);return hr;}
    init_obj(&h->obj,memory_heap_vt,MEMHEAP,d);h->id=wh_get64(result);h->desc=*desc;*out=h;return S_OK;
}
static D3D12_HEAP_DESC * WINAPI memory_heap_desc(MemoryHeap *h,D3D12_HEAP_DESC *out){
    if(!out)fatal("null memory heap description");*out=h->desc;return out;
}
static HRESULT WINAPI create_placed(Device *d,MemoryHeap *h,uint64_t offset,const D3D12_RESOURCE_DESC *desc,D3D12_RESOURCE_STATES state,const D3D12_CLEAR_VALUE *clear,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12Resource,out);if(FAILED(hr))return hr;
    if(!child(h?&h->obj:NULL,d,MEMHEAP)||!desc)return E_INVALIDARG;
    if(h->tile_pool){
        if(d->compute_enabled||clear||state!=D3D12_RESOURCE_STATE_COMMON||!default_buffer_desc(desc))return E_NOTIMPL;
        Resource *r=calloc(1,sizeof(*r));if(!r)return E_OUTOFMEMORY;
        uint8_t b[24],result[8];wh_put64(b,h->id);wh_put64(b+8,offset);wh_put64(b+16,desc->Width);
        hr=status(wh_rpc_call(&d->rpc,57,b,24,result,8));if(FAILED(hr)){free(r);return hr;}
        init_obj(&r->obj,res_vt,RES,d);r->id=wh_get64(result);r->placed=1;r->desc=*desc;r->heap=h->desc.Properties;r->state=state;
        addref(&h->obj);r->placed_pool=h;*out=r;return S_OK;
    }
    if(h->image_heap){
        if(!texture_desc(desc))return E_NOTIMPL;
        int target=(desc->Flags&D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET)!=0;
        if(target!=(h->desc.Flags==D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES)|| (clear&&(!target||clear->Format!=desc->Format)))return E_INVALIDARG;
        if(!texture_state(state,target))return E_NOTIMPL;
        Resource *r=calloc(1,sizeof(*r));if(!r)return E_OUTOFMEMORY;
        uint8_t b[32],result[8];wh_put64(b,h->id);wh_put64(b+8,offset);texture_wire(b+16,desc);
        hr=status(wh_rpc_call(&d->rpc,56,b,sizeof(b),result,8));if(FAILED(hr)){free(r);return hr;}
        init_obj(&r->obj,res_vt,RES,d);r->id=wh_get64(result);r->desc=*desc;r->heap=h->desc.Properties;r->state=state;*out=r;return S_OK;
    }
    if(clear||state!=D3D12_RESOURCE_STATE_COMMON||!shader_buffer_desc(d,desc))return E_NOTIMPL;
    if(!can_assign_va(d,desc))return E_OUTOFMEMORY;
    if(!desc->Width||desc->Width%4||offset%65536||offset>h->desc.SizeInBytes||desc->Width>h->desc.SizeInBytes-offset)return E_INVALIDARG;
    Resource *r=calloc(1,sizeof(*r));if(!r)return E_OUTOFMEMORY;
    uint8_t b[24],result[8];wh_put64(b,h->id);wh_put64(b+8,offset);wh_put64(b+16,desc->Width);
    hr=status(wh_rpc_call(&d->rpc,27,b,24,result,8));if(FAILED(hr)){free(r);return hr;}
    init_obj(&r->obj,res_vt,RES,d);r->id=wh_get64(result);r->placed=1;r->desc=*desc;r->heap=h->desc.Properties;r->state=state;assign_va(d,r);*out=r;return S_OK;
}
/* Explicit opt-in transfer-only reserved buffers. No native GPU VA or
 * shader binding is exposed. In this profile explicit heaps are tile pools,
 * not general placed-resource heaps. */
static HRESULT WINAPI create_reserved(Device *d,const D3D12_RESOURCE_DESC *desc,D3D12_RESOURCE_STATES state,const D3D12_CLEAR_VALUE *clear,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12Resource,out);if(FAILED(hr))return hr;
    if(!d->sparse_guest||clear||!default_buffer_desc(desc)||desc->Width%WH_PAGE||state!=D3D12_RESOURCE_STATE_COMMON)return E_NOTIMPL;
    Resource *r=calloc(1,sizeof(*r));if(!r)return E_OUTOFMEMORY;
    r->tile_refs=calloc((size_t)(desc->Width/WH_PAGE),sizeof(*r->tile_refs));
    if(!r->tile_refs){free(r);return E_OUTOFMEMORY;}
    uint8_t b[8],result[8];wh_put64(b,desc->Width);
    hr=status(wh_rpc_call(&d->rpc,45,b,8,result,8));if(FAILED(hr)){free(r->tile_refs);free(r);return hr;}
    init_obj(&r->obj,res_vt,RES,d);r->id=wh_get64(result);r->desc=*desc;r->state=state;
    r->heap.Type=D3D12_HEAP_TYPE_DEFAULT;r->reserved=1;*out=r;return S_OK;
}
static void WINAPI resource_tiling(Device *d,Resource *r,UINT *tiles,D3D12_PACKED_MIP_INFO *packed,D3D12_TILE_SHAPE *shape,UINT *count,UINT first,D3D12_SUBRESOURCE_TILING *tilings){
    if(!d->sparse_guest||!child(r?&r->obj:NULL,d,RES)||!r->reserved||first!=0||(count&&*count&&!tilings))fatal("unsupported reserved tiling query");
    UINT n=(UINT)(r->desc.Width/WH_PAGE);
    if(tiles)*tiles=n;
    if(packed){memset(packed,0,sizeof(*packed));packed->NumStandardMips=1;packed->StartTileIndexInOverallResource=n;}
    if(shape)*shape=(D3D12_TILE_SHAPE){65536,1,1};
    if(count&&*count){*count=1;*tilings=(D3D12_SUBRESOURCE_TILING){n,1,1,0};}
}
static void update_tiles_now(Queue *q,Resource *r,UINT regions,const D3D12_TILED_RESOURCE_COORDINATE *coord,const D3D12_TILE_REGION_SIZE *size,MemoryHeap *h,UINT ranges,const D3D12_TILE_RANGE_FLAGS *range_flags,const UINT *offsets,const UINT *counts,D3D12_TILE_MAPPING_FLAGS flags){
    Device *d=q->obj.parent;
    if(!d->sparse_guest||!child(r?&r->obj:NULL,d,RES)||!r->reserved||
        q->type!=D3D12_COMMAND_LIST_TYPE_COPY||!regions||regions>64||!ranges||ranges>64||
        !coord||!size||!counts||flags!=D3D12_TILE_MAPPING_FLAG_NONE)
        fatal("unsupported tile mapping profile");
    if(h&&(!child(&h->obj,d,MEMHEAP)||!h->tile_pool))fatal("invalid tile heap");
    unsigned tiles[64],used=0;
    for(UINT j=0;j<regions;j++){
        unsigned first=coord[j].X,n=size[j].NumTiles;
        if(coord[j].Y||coord[j].Z||coord[j].Subresource||size[j].UseBox||!n||
            first>=r->desc.Width/WH_PAGE||n>r->desc.Width/WH_PAGE-first||n>64-used)fatal("invalid tile region");
        for(unsigned i=first;i<first+n;i++){
            for(unsigned k=0;k<used;k++)if(tiles[k]==i)fatal("duplicate virtual tile");tiles[used++]=i;
        }
    }
    uint8_t packet[8+64*32];wh_put64(packet,r->id);
    unsigned pos=0,records=0;MemoryHeap *next[64];for(unsigned i=0;i<used;i++)next[i]=r->tile_refs[tiles[i]];
    for(UINT j=0;j<ranges;j++){
        UINT n=counts[j];if(!n||n>used-pos)fatal("invalid tile range count");
        D3D12_TILE_RANGE_FLAGS f=range_flags?range_flags[j]:D3D12_TILE_RANGE_FLAG_NONE;
        if(f==D3D12_TILE_RANGE_FLAG_SKIP){if(!h)fatal("skip requires heap");pos+=n;continue;}
        if(f==D3D12_TILE_RANGE_FLAG_NONE){
            if(!h||!offsets||offsets[j]>=h->desc.SizeInBytes/WH_PAGE||n>h->desc.SizeInBytes/WH_PAGE-offsets[j])fatal("invalid physical tile range");
        }else if(f!=D3D12_TILE_RANGE_FLAG_NULL)fatal("unsupported tile range flag");
        for(unsigned k=0;k<n;){
            unsigned run=1,first=tiles[pos+k];
            while(k+run<n&&tiles[pos+k+run]==first+run)run++;
            for(unsigned i=pos+k;i<pos+k+run;i++){
                if(f==D3D12_TILE_RANGE_FLAG_NULL){if(!next[i])fatal("invalid tile unmap");next[i]=NULL;}
                else{next[i]=h;}
            }
            uint8_t *p=packet+8+records*32;
            wh_put64(p,(uint64_t)first*WH_PAGE);wh_put64(p+8,f==D3D12_TILE_RANGE_FLAG_NONE?h->id:0);
            wh_put64(p+16,f==D3D12_TILE_RANGE_FLAG_NONE?(uint64_t)offsets[j]+k:0);wh_put64(p+24,run);
            records++;k+=run;
        }
        pos+=n;
    }
    if(pos!=used)fatal("tile count mismatch");
    if(!records)return;
    if(wh_rpc_call(&d->rpc,58,packet,8+32*records,NULL,0))fatal("native tile regions failed");
    // Add new references before dropping any old ones. Guest and host
    // state change only after the complete mapping operation succeeds.
    for(unsigned i=0;i<used;i++)if(next[i]&&next[i]!=r->tile_refs[tiles[i]])addref(&next[i]->obj);
    for(unsigned i=0;i<used;i++){MemoryHeap *old=r->tile_refs[tiles[i]];r->tile_refs[tiles[i]]=next[i];if(old&&old!=next[i])release(&old->obj);}
}
static int sparse_range(const Resource *r,uint64_t offset,uint64_t bytes){
    if(!r->reserved)return 1;
    if(!bytes||offset>=r->desc.Width||bytes>r->desc.Width-offset)return 0;
    for(uint64_t i=offset/WH_PAGE;i<=(offset+bytes-1)/WH_PAGE;i++)if(!r->tile_refs[i])return 0;
    return 1;
}
/* Registered page ranges are metadata only. Each source acquires its own
 * backing hold. The callback conservatively retires every old source. */
static HRESULT WINAPI register_pages(Device *d,uint64_t base,UINT count,SIZE_T *out){
    if(!out)return E_POINTER;*out=0;
    uint64_t bytes=(uint64_t)count*WH_PAGE;
    if(!base||base%WH_PAGE||!count||count>WH_MAX_RUNS||!vm_range_fits(base,bytes))return E_INVALIDARG;
    unsigned free_slot=64;
    for(unsigned i=0;i<64;i++){
        PagePool *p=&d->pools[i];
        if(!p->token){if(free_slot==64)free_slot=i;continue;}
        if(base<p->base+p->bytes&&p->base<base+bytes)return E_INVALIDARG;
    }
    if(free_slot==64||d->next_pool==UINT64_MAX)return E_OUTOFMEMORY;
    if(!d->xmem){
        if(!GetModuleHandleExW(0,L"xmem.dll",&d->xmem))return E_NOTIMPL;
        d->set_invalidation=(SetInvalidation)(Slot)GetProcAddress(d->xmem,"TuxBoxSetBackingInvalidationCallback");
        if(!d->set_invalidation){FreeLibrary(d->xmem);d->xmem=NULL;return E_NOTIMPL;}
        subscribe_backing(d);
    }
    WhBacking probe={0};WhMapping guard={0};
    HRESULT hr=wh_mapping_attach(&guard,base,bytes);if(FAILED(hr))return hr;
    hr=wh_access_acquire(base,bytes,&probe);
    wh_backing_release(&probe);int live=wh_mapping_live(&guard);wh_mapping_detach(&guard);
    if(FAILED(hr)||!live)return FAILED(hr)?hr:E_FAIL;
    uint64_t token=++d->next_pool;
    d->pools[free_slot]=(PagePool){base,bytes,token};*out=(SIZE_T)token;return S_OK;
}
static void WINAPI unregister_pages(Device *d,SIZE_T token){
    for(unsigned i=0;i<64;i++)if(token&&d->pools[i].token==token){d->pools[i]=(PagePool){0};return;}
}
static HRESULT WINAPI create_virtual(Device *d,uint64_t address,const D3D12_RESOURCE_DESC *desc,D3D12_RESOURCE_STATES state,const D3D12_CLEAR_VALUE *clear,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12Resource,out);if(FAILED(hr))return hr;
    if(!default_buffer_desc(desc)||desc->Width>16u*1024u*1024u||clear||(state!=D3D12_RESOURCE_STATE_GENERIC_READ&&!(d->xmem_writeback&&state==D3D12_RESOURCE_STATE_COPY_DEST)))return E_NOTIMPL;
    if(!address||address%4||!vm_range_fits(address,desc->Width))return E_INVALIDARG;
    uint64_t start=address&~(WH_PAGE-1),end=address+desc->Width;
    if(end>UINT64_MAX-(WH_PAGE-1))return E_INVALIDARG;
    uint64_t bytes=((end+WH_PAGE-1)&~(WH_PAGE-1))-start;
    PagePool *pool=NULL;
    for(unsigned i=0;i<64;i++){PagePool *p=&d->pools[i];if(p->token&&start>=p->base&&bytes<=p->bytes&&start-p->base<=p->bytes-bytes){pool=p;break;}}
    if(!pool)return E_INVALIDARG;
    Resource *r=calloc(1,sizeof(*r));if(!r)return E_OUTOFMEMORY;
    r->backing=calloc(1,sizeof(*r->backing));if(!r->backing){free(r);return E_OUTOFMEMORY;}
    hr=wh_mapping_attach(&r->mapping,start,bytes);
    if(SUCCEEDED(hr))hr=d->xmem_access?wh_access_acquire(start,bytes,r->backing):wh_backing_acquire(start,bytes,r->backing);
    if(FAILED(hr)||!wh_mapping_live(&r->mapping)){wh_mapping_detach(&r->mapping);wh_backing_release(r->backing);free(r->backing);free(r);return FAILED(hr)?hr:E_FAIL;}
    if(d->xmem_access){
        // Keep only the aligned guest interval, not host addresses or a hold.
        wh_backing_release(r->backing);r->backing->base=start;r->backing->bytes=bytes;
    }
    uint8_t b[8],result[8];wh_put64(b,desc->Width);
    hr=status(wh_rpc_call(&d->rpc,10,b,8,result,8));
    if(FAILED(hr)){wh_mapping_detach(&r->mapping);wh_backing_release(r->backing);free(r->backing);free(r);return hr;}
    init_obj(&r->obj,res_vt,RES,d);r->id=wh_get64(result);r->desc=*desc;r->state=state;r->heap.Type=state==D3D12_RESOURCE_STATE_COPY_DEST?D3D12_HEAP_TYPE_READBACK:D3D12_HEAP_TYPE_UPLOAD;
    r->guest_va=address;r->pool=pool->token;*out=r;return S_OK;
}
// The caller owns a local lease only in the short-access profile. The
// legacy path borrows its resource-lifetime backing, never releases it here.
static HRESULT project_virtual(Resource *r,uint64_t offset,uint64_t bytes,WhBacking *lease,WhBackingRun *runs,uint32_t *count){
    if(!r->backing||!range(r,offset,bytes)||!backing_live(r))return E_INVALIDARG;
    const WhBacking *b=r->backing;
    if(r->obj.parent->xmem_access){
        uint64_t address=r->guest_va+offset,start=address&~(WH_PAGE-1),end=address+bytes;
        if(end>UINT64_MAX-(WH_PAGE-1))return E_INVALIDARG;
        HRESULT hr=wh_access_acquire(start,((end+WH_PAGE-1)&~(WH_PAGE-1))-start,lease);
        if(FAILED(hr))return hr;
        b=lease;
    }
    HRESULT hr=wh_backing_project(b,r->guest_va+offset,bytes,runs,count);
    if(FAILED(hr)||!backing_live(r)){wh_backing_release(lease);return FAILED(hr)?hr:E_FAIL;}
    return S_OK;
}
static HRESULT upload_virtual(Resource *r,uint64_t offset,uint64_t bytes){
    WhBacking lease={0};WhBackingRun runs[WH_MAX_RUNS];uint32_t count=WH_MAX_RUNS;
    HRESULT hr=project_virtual(r,offset,bytes,&lease,runs,&count);if(FAILED(hr))return hr;
    uint8_t *packet=malloc((size_t)bytes+16);if(!packet){wh_backing_release(&lease);return E_OUTOFMEMORY;}
    wh_put64(packet,r->id);wh_put64(packet+8,offset);size_t pos=16;
    for(uint32_t i=0;i<count;i++){
        SIZE_T read=0;
        if(!ReadProcessMemory(GetCurrentProcess(),(const void *)(uintptr_t)runs[i].address,packet+pos,(SIZE_T)runs[i].bytes,&read)||read!=runs[i].bytes){hr=E_FAIL;break;}
        pos+=(size_t)read;
    }
    wh_backing_release(&lease);
    if(FAILED(hr)||pos!=bytes+16||!backing_live(r)){free(packet);return E_FAIL;}
    hr=status(wh_rpc_call(&r->obj.parent->rpc,11,packet,pos,NULL,0));free(packet);
    return backing_live(r)?hr:E_FAIL;
}
/* Copy-only staged writeback. The XMem hold protects the acquired backing
 * allocation, not the current guest mapping. The caller must externally
 * synchronize guest CPU accesses and remapping across this submission.
 * No writable shader VA, persistent Vulkan alias or zero-copy claim. */
static int writable_run(uint64_t address,uint64_t bytes){
    if(!address||bytes>UINT64_MAX-address)return 0;
    uint64_t end=address+bytes;
    while(address<end){
        MEMORY_BASIC_INFORMATION m;
        if(!VirtualQuery((const void *)(uintptr_t)address,&m,sizeof(m))||m.State!=MEM_COMMIT||
           (m.Protect&(PAGE_GUARD|PAGE_NOACCESS)))return 0;
        DWORD protection=m.Protect&0xff;
        if(protection!=PAGE_READWRITE&&protection!=PAGE_EXECUTE_READWRITE)return 0;
        uint64_t base=(uint64_t)(uintptr_t)m.BaseAddress;
        if(base>address||m.RegionSize>UINT64_MAX-base||base+m.RegionSize<=address)return 0;
        address=base+m.RegionSize;
    }
    return 1;
}
typedef void (WINAPI *NoteWrite)(uint64_t,uint64_t);
static HRESULT writable_projection(Resource *r,uint64_t offset,uint64_t bytes,WhBacking *lease,WhBackingRun *runs,uint32_t *count){
    if(r->state!=D3D12_RESOURCE_STATE_COPY_DEST)return E_INVALIDARG;
    HRESULT hr=project_virtual(r,offset,bytes,lease,runs,count);
    if(FAILED(hr))return hr;
    if(r->obj.parent->xmem_access&&!GetProcAddress(lease->module,"TuxBoxNotePhysicalWrite")){wh_backing_release(lease);return E_NOTIMPL;}
    for(uint32_t i=0;i<*count;i++)if(!writable_run(runs[i].address,runs[i].bytes)){wh_backing_release(lease);return E_ACCESSDENIED;}
    if(!backing_live(r)){wh_backing_release(lease);return E_FAIL;}
    return S_OK;
}
static HRESULT download_virtual(Resource *r,uint64_t offset,uint64_t bytes){
    // Read GPU staging into local memory before acquiring the CPU lease.
    uint8_t *data=malloc((size_t)bytes);if(!data)return E_OUTOFMEMORY;
    uint8_t packet[20];wh_put64(packet,r->id);wh_put64(packet+8,offset);wh_put32(packet+16,(uint32_t)bytes);
    HRESULT hr=status(wh_rpc_call(&r->obj.parent->rpc,12,packet,sizeof(packet),data,(size_t)bytes));
    if(FAILED(hr)||!backing_live(r)){free(data);return FAILED(hr)?hr:E_FAIL;}
    WhBacking lease={0};WhBackingRun runs[WH_MAX_RUNS];uint32_t count=WH_MAX_RUNS;
    hr=writable_projection(r,offset,bytes,&lease,runs,&count);if(FAILED(hr)){free(data);return hr;}
    NoteWrite note=lease.module?(NoteWrite)(Slot)GetProcAddress(lease.module,"TuxBoxNotePhysicalWrite"):NULL;
    size_t pos=0;
    for(uint32_t i=0;i<count;i++){
        SIZE_T written=0;
        if(!backing_live(r)){hr=E_FAIL;break;}
        BOOL ok=WriteProcessMemory(GetCurrentProcess(),(void *)(uintptr_t)runs[i].address,data+pos,(SIZE_T)runs[i].bytes,&written);
        if(written>runs[i].bytes){hr=E_FAIL;break;}
        // Publish the guest virtual interval, not the process pointer.
        // Even a reported partial write must notify tracking.
        if(note&&written)note(r->guest_va+offset+pos,written);
        if(!ok||written!=runs[i].bytes){hr=E_FAIL;break;}
        pos+=(size_t)written;
    }
    wh_backing_release(&lease);free(data);
    return SUCCEEDED(hr)&&pos==bytes&&backing_live(r)?S_OK:E_FAIL;
}
/* One explicit synthetic RTS0 profile: one pixel-visible root constant
 * parameter, b0 space0, four DWORDs. Never infer arbitrary SGPR packing. */
static HRESULT WINAPI create_root(Device *d,UINT node,const void *data,SIZE_T n,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12RootSignature,out);if(FAILED(hr))return hr;
    static const uint32_t header[]={1,92,1,36,0x30535452,48};
    static const uint32_t body[]={1,1,24,0,48,0,1,5,36,0,0,4};
    static const uint32_t cs_header[]={1,88,1,36,0x30535452,44};
    static const uint32_t cs_body[]={1,1,24,0,44,0,4,0,36,0,0};
    const uint8_t *b=data;
    if(node>1||!b||n<32||n>1048576||memcmp(b,"DXBC",4))return E_NOTIMPL;
    int graphics=n==92&&!memcmp(b+20,header,sizeof(header))&&!memcmp(b+44,body,sizeof(body));
    int legacy=n==88&&!memcmp(b+20,cs_header,sizeof(cs_header))&&!memcmp(b+44,cs_body,sizeof(cs_body));
    int inline_abi=!graphics&&d->inline_roots;
    if(!graphics&&(!d->compute_enabled||(!legacy&&!inline_abi)))return E_NOTIMPL;
    Root *r=calloc(1,sizeof(*r)+n);if(!r)return E_OUTOFMEMORY;
    if(inline_abi){
        uint8_t result[128];hr=status(wh_rpc_call(&d->rpc,41,b,n,result,sizeof(result)));
        if(FAILED(hr)){free(r);return hr;}
        for(unsigned i=0;i<32;i++)r->layout[i]=wh_get32(result+4*i);
        if(!r->layout[0]||r->layout[0]>27||r->layout[1]<5||r->layout[1]>31){free(r);return E_FAIL;}
    }
    init_obj(&r->obj,root_vt,ROOT,d);memcpy(r->bytes,b,n);r->len=n;r->compute=!graphics;r->inline_abi=inline_abi;*out=r;return S_OK;
}
static HRESULT WINAPI create_graphics_pipeline(Device *d,const D3D12_GRAPHICS_PIPELINE_STATE_DESC *p,UINT extensions,const void *ext,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12PipelineState,out);if(FAILED(hr))return hr;
    if(!p||extensions||ext)return E_NOTIMPL;
    Root *r=(Root *)p->pRootSignature;
    if(!child(r?&r->obj:NULL,d,ROOT)||r->compute||!p->VS.pShaderBytecode||!p->PS.pShaderBytecode||
       !p->VS.BytecodeLength||!p->PS.BytecodeLength||p->VS.BytecodeLength>1048576||p->PS.BytecodeLength>1048576)return E_INVALIDARG;
    if(p->DS.BytecodeLength||p->HS.BytecodeLength||p->GS.BytecodeLength||p->StreamOutput.NumEntries||
       p->StreamOutput.NumStrides||p->InputLayout.NumElements||p->IBStripCutValue||p->Flags||p->CachedPSO.CachedBlobSizeInBytes||
       p->NodeMask>1||p->NumRenderTargets!=1||!color_texel(p->RTVFormats[0])||p->DSVFormat!=DXGI_FORMAT_UNKNOWN||
       p->PrimitiveTopologyType!=D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE||p->SampleDesc.Count!=1||p->SampleDesc.Quality||p->SampleMask!=UINT32_MAX||
       p->BlendState.AlphaToCoverageEnable||p->BlendState.IndependentBlendEnable||p->BlendState.RenderTarget[0].BlendEnable||
       p->BlendState.RenderTarget[0].LogicOpEnable||p->BlendState.RenderTarget[0].RenderTargetWriteMask!=15||
       p->DepthStencilState.DepthEnable||p->DepthStencilState.StencilEnable||p->RasterizerState.FillMode!=D3D12_FILL_MODE_SOLID||
       p->RasterizerState.CullMode!=D3D12_CULL_MODE_NONE||!p->RasterizerState.DepthClipEnable||
       p->RasterizerState.DepthBias||p->RasterizerState.DepthBiasClamp||p->RasterizerState.SlopeScaledDepthBias||
       p->RasterizerState.MultisampleEnable||p->RasterizerState.AntialiasedLineEnable||p->RasterizerState.ForcedSampleCount||
       p->RasterizerState.ConservativeRaster)return E_NOTIMPL;
    size_t v=p->VS.BytecodeLength,f=p->PS.BytecodeLength,n=16+92+v+f;
    uint8_t *b=malloc(n),result[8];Pipeline *o=calloc(1,sizeof(*o));if(!b||!o){free(b);free(o);return E_OUTOFMEMORY;}
    wh_put32(b,(uint32_t)p->RTVFormats[0]);wh_put32(b+4,92);wh_put32(b+8,(uint32_t)v);wh_put32(b+12,(uint32_t)f);
    memcpy(b+16,r->bytes,92);memcpy(b+108,p->VS.pShaderBytecode,v);memcpy(b+108+v,p->PS.pShaderBytecode,f);
    hr=status(wh_rpc_call(&d->rpc,39,b,n,result,8));free(b);if(FAILED(hr)){free(o);return hr;}
    init_obj(&o->obj,pipeline_vt,PIPELINE,d);o->id=wh_get64(result);o->root=r;o->format=p->RTVFormats[0];addref(&r->obj);*out=o;return S_OK;
}
static HRESULT WINAPI create_compute_pipeline(Device *d,const D3D12_COMPUTE_PIPELINE_STATE_DESC *p,UINT extensions,const void *ext,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12PipelineState,out);if(FAILED(hr))return hr;
    if(!d->compute_enabled||!p||extensions||ext||p->NodeMask>1||p->Flags||p->CachedPSO.CachedBlobSizeInBytes)return E_NOTIMPL;
    Root *r=(Root *)p->pRootSignature;
    if(!child(r?&r->obj:NULL,d,ROOT)||!r->compute||!p->CS.pShaderBytecode||!p->CS.BytecodeLength||p->CS.BytecodeLength>1048576)return E_INVALIDARG;
    size_t n=8+r->len+p->CS.BytecodeLength;uint8_t *b=malloc(n),result[8];Pipeline *o=calloc(1,sizeof(*o));
    if(!b||!o){free(b);free(o);return E_OUTOFMEMORY;}
    wh_put32(b,(uint32_t)r->len);wh_put32(b+4,(uint32_t)p->CS.BytecodeLength);memcpy(b+8,r->bytes,r->len);memcpy(b+8+r->len,p->CS.pShaderBytecode,p->CS.BytecodeLength);
    hr=status(wh_rpc_call(&d->rpc,35,b,n,result,8));free(b);if(FAILED(hr)){free(o);return hr;}
    init_obj(&o->obj,pipeline_vt,PIPELINE,d);o->compute=1;o->id=wh_get64(result);o->root=r;addref(&r->obj);*out=o;return S_OK;
}
// Measured Xbox slot 67: root followed by four (pointer,size) pairs.
// Build one exact native identity, including optional unknown sections.
typedef struct { const void *data; uint64_t bytes; } NativePart;
typedef struct { Root *root; NativePart parts[4]; } NativeComputeDesc;
_Static_assert(sizeof(NativePart)==16,"native part ABI");
_Static_assert(offsetof(NativeComputeDesc,parts)==8&&sizeof(NativeComputeDesc)==72,"native compute ABI");
static HRESULT WINAPI deserialize_compute(Device *d,const NativeComputeDesc *desc,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12PipelineState,out);if(FAILED(hr))return hr;
    if(!d->compute_enabled||!desc||!child(desc->root?&desc->root->obj:NULL,d,ROOT)||!desc->root->compute)return E_INVALIDARG;
    if(desc->parts[0].bytes!=28||!desc->parts[2].bytes||desc->parts[2].bytes%4)return E_INVALIDARG;
    static const uint32_t kinds[]={0,1,6,7};
    size_t count=0,total=16;
    for(unsigned i=0;i<4;i++){
        const NativePart *p=&desc->parts[i];
        if((p->data==NULL)!=(p->bytes==0)||p->bytes>1048576||
           (p->bytes&&(total>1048576-16||p->bytes>1048576-total-16)))return E_INVALIDARG;
        if(p->bytes){count++;total+=16+(size_t)p->bytes;}
    }
    uint8_t *b=calloc(1,total);if(!b)return E_OUTOFMEMORY;
    memcpy(b,"FSPX",4);wh_put32(b+4,1);wh_put32(b+8,(uint32_t)count);wh_put32(b+12,(uint32_t)total);
    size_t at=16,offset=16+count*16;
    for(unsigned i=0;i<4;i++){
        const NativePart *p=&desc->parts[i];if(!p->bytes)continue;
        wh_put32(b+at,kinds[i]);wh_put32(b+at+4,(uint32_t)offset);wh_put32(b+at+8,(uint32_t)p->bytes);
        memcpy(b+offset,p->data,(size_t)p->bytes);offset+=(size_t)p->bytes;at+=16;
    }
    D3D12_COMPUTE_PIPELINE_STATE_DESC p={0};
    p.pRootSignature=(ID3D12RootSignature *)desc->root;p.CS=(D3D12_SHADER_BYTECODE){b,total};
    hr=create_compute_pipeline(d,&p,0,NULL,iid,out);free(b);return hr;
}
static HRESULT WINAPI create_list(Device *d,const uint32_t *desc,Allocator *a,void *initial,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12GraphicsCommandList,out);if(FAILED(hr))return hr;
    if(!desc||!child(a?&a->obj:NULL,d,ALLOC))return E_INVALIDARG;
    if(desc[0]!=(uint32_t)a->type||desc[1]!=0||desc[2]!=1||desc[3]!=0||initial)return E_NOTIMPL;
    List *l=calloc(1,sizeof(*l));if(!l)return E_OUTOFMEMORY;
    init_obj(&l->obj,list_vt,LIST,d);addref(&a->obj);l->allocator=a;l->generation=a->generation;l->phase=FRESH;*out=l;return S_OK;
}
static D3D12_COMMAND_LIST_TYPE WINAPI list_type(List *l){return l->allocator->type;}
static HRESULT WINAPI reset_list(List *l,Allocator *a,void *initial){
    if(initial)return E_NOTIMPL;
    if(!child(a?&a->obj:NULL,l->obj.parent,ALLOC)||a->recording||l->phase==OPEN||a->type!=l->allocator->type)return E_INVALIDARG;
    addref(&a->obj);clear_list(l);release(&l->allocator->obj);
    l->allocator=a;l->generation=a->generation;l->phase=OPEN;l->error=S_OK;a->recording=1;return S_OK;
}
static HRESULT WINAPI close_list(List *l){
    if(l->phase==CLOSED)return E_FAIL;
    if(l->phase==OPEN)l->allocator->recording=0;
    l->phase=CLOSED;return l->error;
}
static void WINAPI copy_buffer(List *l,Resource *dst,uint64_t doff,Resource *src,uint64_t so,uint64_t n){
    if(l->phase==FRESH){
        if(l->allocator->recording||l->generation!=l->allocator->generation){l->error=E_FAIL;return;}
        l->phase=OPEN;l->allocator->recording=1;
    }
    if(l->phase!=OPEN||FAILED(l->error)){l->error=E_FAIL;return;}
    int mixed=l->allocator->type==D3D12_COMMAND_LIST_TYPE_COMPUTE||l->allocator->type==D3D12_COMMAND_LIST_TYPE_DIRECT;
    if(l->allocator->type!=D3D12_COMMAND_LIST_TYPE_COPY&&!mixed){l->error=E_NOTIMPL;return;}
    if(!child(dst?&dst->obj:NULL,l->obj.parent,RES)||!child(src?&src->obj:NULL,l->obj.parent,RES)||
       (dst->backing&&(!l->obj.parent->xmem_writeback||dst->state!=D3D12_RESOURCE_STATE_COPY_DEST||!backing_live(dst)))||!backing_live(src)||(dst->heap.Type!=D3D12_HEAP_TYPE_READBACK&&!dst->placed&&!dst->reserved)||(src->heap.Type!=D3D12_HEAP_TYPE_UPLOAD&&!src->placed&&!src->reserved)||
       !range(dst,doff,n)||!range(src,so,n)||doff%4||so%4||n%4||l->count==64){l->error=E_INVALIDARG;return;}
    if(mixed&&(src->backing||dst->backing||src->reserved||dst->reserved)){l->error=E_NOTIMPL;return;}
    if(!resource_resident(src)||!resource_resident(dst)||!sparse_range(src,so,n)||!sparse_range(dst,doff,n)){l->error=E_INVALIDARG;return;}
    if(l->ordered_count>=192){l->error=E_INVALIDARG;return;}l->ordered[l->ordered_count++]=(uint8_t)l->count;
    addref(&src->obj);addref(&dst->obj);l->copies[l->count++]=(Copy){src,dst,so,doff,n};
}
static int descriptor_type(Device *d,D3D12_DESCRIPTOR_HEAP_TYPE type){
    return type==D3D12_DESCRIPTOR_HEAP_TYPE_RTV||
        (d->descriptor_heaps&&(type==D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV||type==D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER));
}
static HRESULT WINAPI create_heap(Device *d,const D3D12_DESCRIPTOR_HEAP_DESC *desc,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12DescriptorHeap,out);if(FAILED(hr))return hr;
    if(!desc||!descriptor_type(d,desc->Type)||!desc->NumDescriptors||desc->NodeMask>1)return E_NOTIMPL;
    if(desc->Flags!=D3D12_DESCRIPTOR_HEAP_FLAG_NONE&&desc->Flags!=D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE)return E_INVALIDARG;
    if(desc->Type==D3D12_DESCRIPTOR_HEAP_TYPE_RTV&&desc->Flags!=D3D12_DESCRIPTOR_HEAP_FLAG_NONE)return E_INVALIDARG;
    unsigned limit=d->descriptor_heaps?WH_DESCRIPTOR_MAX:64;
    if(desc->Type==D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER)limit=2048;
    if(desc->NumDescriptors>limit||desc->NumDescriptors>WH_DESCRIPTOR_TOTAL-d->descriptor_count)return E_OUTOFMEMORY;
    uint64_t extent=(uint64_t)desc->NumDescriptors*32;
    if(d->next_descriptor>WH_DESCRIPTOR_GPU_TAG-extent-32)return E_OUTOFMEMORY;
    Heap *h=calloc(1,sizeof(*h)+(size_t)desc->NumDescriptors*sizeof(Descriptor));if(!h)return E_OUTOFMEMORY;
    init_obj(&h->obj,heap_vt,HEAP,d);h->desc=*desc;h->base=d->next_descriptor;d->next_descriptor+=extent+32;
    h->next=d->heaps;d->heaps=h;d->descriptor_count+=desc->NumDescriptors;*out=h;return S_OK;
}
static UINT WINAPI increment_size(Device *d,D3D12_DESCRIPTOR_HEAP_TYPE type){if(!descriptor_type(d,type))fatal("unsupported descriptor type");return 32;}
static D3D12_DESCRIPTOR_HEAP_DESC * WINAPI heap_desc(Heap *h,D3D12_DESCRIPTOR_HEAP_DESC *out){if(!out)fatal("null heap desc");*out=h->desc;return out;}
static SIZE_T WINAPI cpu_handle(Heap *h){return (SIZE_T)h->base;}
/* Opaque handles in the staged metadata profile, not yet shader arena VAs. */
static UINT64 WINAPI gpu_handle(Heap *h){return h->desc.Flags==D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE?h->base|WH_DESCRIPTOR_GPU_TAG:0;}
static Descriptor *descriptor_span(Device *d,D3D12_DESCRIPTOR_HEAP_TYPE type,uint64_t handle,UINT count){
    if(!count||!descriptor_type(d,type))return NULL;
    for(Heap *h=d->heaps;h;h=h->next){
        if(h->desc.Type!=type||handle<h->base||(handle-h->base)%32)continue;
        uint64_t index=(handle-h->base)/32;
        if(index<h->desc.NumDescriptors&&count<=h->desc.NumDescriptors-index)return &h->slots[index];
    }
    return NULL;
}
static Resource **rtv_slot(Device *d,uint64_t handle){
    Descriptor *s=descriptor_span(d,D3D12_DESCRIPTOR_HEAP_TYPE_RTV,handle,1);
    return s?&s->resource:NULL;
}
static void store_descriptor(Descriptor *dst,Descriptor src){
    if(src.resource!=dst->resource){
        if(src.resource)addref(&src.resource->obj);
        if(dst->resource)release(&dst->resource->obj);
    }
    *dst=src;
}
/* Explicit view is equivalent to the existing native whole-image view
 * only for the already-supported typed, single-layer/mip, single-plane
 * texture. Do not silently accept reinterpretation or subresource views. */
static int texture_rtv_compatible(const Resource *r,const D3D12_RENDER_TARGET_VIEW_DESC *desc){
    return r->desc.Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D&&(r->desc.Flags&D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET)!=0&&
        r->desc.MipLevels==1&&r->desc.DepthOrArraySize==1&&r->desc.SampleDesc.Count==1&&
        (!desc||(desc->Format==r->desc.Format&&desc->ViewDimension==D3D12_RTV_DIMENSION_TEXTURE2D&&
                 desc->Texture2D.MipSlice==0&&desc->Texture2D.PlaneSlice==0));
}
static void WINAPI create_rtv(Device *d,Resource *r,const D3D12_RENDER_TARGET_VIEW_DESC *desc,D3D12_CPU_DESCRIPTOR_HANDLE handle){
    Descriptor *slot=descriptor_span(d,D3D12_DESCRIPTOR_HEAP_TYPE_RTV,handle.ptr,1);
    if(!slot||!child(r?&r->obj:NULL,d,RES)||!texture_rtv_compatible(r,desc))fatal("unsupported RTV descriptor");
    store_descriptor(slot,(Descriptor){.resource=r,.kind=VIEW_RTV});
}
static void WINAPI create_cbv(Device *d,const D3D12_CONSTANT_BUFFER_VIEW_DESC *desc,D3D12_CPU_DESCRIPTOR_HANDLE handle){
    Descriptor *slot=descriptor_span(d,D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,handle.ptr,1);
    if(!slot||!desc||!desc->BufferLocation||desc->BufferLocation%256||!desc->SizeInBytes||desc->SizeInBytes%256||desc->SizeInBytes>65536)fatal("unsupported CBV descriptor");
    Resource *r=wh_va_find(&d->va_index,desc->BufferLocation,desc->SizeInBytes);
    if(!r||!r->placed||r->backing)fatal("invalid CBV backing");
    Descriptor view={.resource=r,.kind=VIEW_CBV};view.data.cbv=*desc;store_descriptor(slot,view);
}
static int buffer_view_range(Resource *r,uint64_t first,UINT count,UINT stride,int raw,DXGI_FORMAT format){
    if(!r||r->desc.Dimension!=D3D12_RESOURCE_DIMENSION_BUFFER||!r->placed||r->backing||!count)return 0;
    uint64_t element=0;
    if(raw&&format==DXGI_FORMAT_R32_TYPELESS&&!stride)element=4;
    else if(!raw&&format==DXGI_FORMAT_UNKNOWN&&stride&&stride<=2048&&stride%4==0)element=stride;
    if(!element||first>UINT64_MAX/element)return 0;
    return range(r,first*element,(uint64_t)count*element);
}
static void WINAPI create_srv(Device *d,Resource *r,const D3D12_SHADER_RESOURCE_VIEW_DESC *desc,D3D12_CPU_DESCRIPTOR_HANDLE handle){
    Descriptor *slot=descriptor_span(d,D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,handle.ptr,1);
    if(!slot||!child(r?&r->obj:NULL,d,RES)||!desc||desc->ViewDimension!=D3D12_SRV_DIMENSION_BUFFER||
       desc->Shader4ComponentMapping!=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING||
       (desc->Buffer.Flags!=D3D12_BUFFER_SRV_FLAG_NONE&&desc->Buffer.Flags!=D3D12_BUFFER_SRV_FLAG_RAW)||
       !buffer_view_range(r,desc->Buffer.FirstElement,desc->Buffer.NumElements,desc->Buffer.StructureByteStride,desc->Buffer.Flags==D3D12_BUFFER_SRV_FLAG_RAW,desc->Format))fatal("unsupported buffer SRV");
    Descriptor view={.resource=r,.kind=VIEW_SRV};view.data.srv=*desc;store_descriptor(slot,view);
}
static void WINAPI create_uav(Device *d,Resource *r,Resource *counter,const D3D12_UNORDERED_ACCESS_VIEW_DESC *desc,D3D12_CPU_DESCRIPTOR_HANDLE handle){
    Descriptor *slot=descriptor_span(d,D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,handle.ptr,1);
    if(!slot||!child(r?&r->obj:NULL,d,RES)||counter||!desc||desc->ViewDimension!=D3D12_UAV_DIMENSION_BUFFER||
       r->desc.Flags!=D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS||desc->Buffer.CounterOffsetInBytes||
       (desc->Buffer.Flags!=D3D12_BUFFER_UAV_FLAG_NONE&&desc->Buffer.Flags!=D3D12_BUFFER_UAV_FLAG_RAW)||
       !buffer_view_range(r,desc->Buffer.FirstElement,desc->Buffer.NumElements,desc->Buffer.StructureByteStride,desc->Buffer.Flags==D3D12_BUFFER_UAV_FLAG_RAW,desc->Format))fatal("unsupported buffer UAV");
    Descriptor view={.resource=r,.kind=VIEW_UAV};view.data.uav=*desc;store_descriptor(slot,view);
}
static void WINAPI create_sampler(Device *d,const D3D12_SAMPLER_DESC *desc,D3D12_CPU_DESCRIPTOR_HANDLE handle){
    Descriptor *slot=descriptor_span(d,D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER,handle.ptr,1);
    if(!slot||!desc||(desc->Filter!=D3D12_FILTER_MIN_MAG_MIP_POINT&&desc->Filter!=D3D12_FILTER_MIN_MAG_MIP_LINEAR)||
       desc->AddressU<D3D12_TEXTURE_ADDRESS_MODE_WRAP||desc->AddressU>D3D12_TEXTURE_ADDRESS_MODE_CLAMP||
       desc->AddressV<D3D12_TEXTURE_ADDRESS_MODE_WRAP||desc->AddressV>D3D12_TEXTURE_ADDRESS_MODE_CLAMP||
       desc->AddressW<D3D12_TEXTURE_ADDRESS_MODE_WRAP||desc->AddressW>D3D12_TEXTURE_ADDRESS_MODE_CLAMP||
       !isfinite(desc->MipLODBias)||!isfinite(desc->MinLOD)||!isfinite(desc->MaxLOD)||desc->MinLOD>desc->MaxLOD||
       desc->MaxAnisotropy>1)fatal("unsupported sampler descriptor");
    Descriptor view={.kind=VIEW_SAMPLER};view.data.sampler=*desc;store_descriptor(slot,view);
}
static void WINAPI copy_descriptors(Device *d,UINT nd,const D3D12_CPU_DESCRIPTOR_HANDLE *dst,const UINT *ds,
                                   UINT ns,const D3D12_CPU_DESCRIPTOR_HANDLE *src,const UINT *ss,D3D12_DESCRIPTOR_HEAP_TYPE type){
    if(!descriptor_type(d,type)||nd>WH_DESCRIPTOR_MAX||ns>WH_DESCRIPTOR_MAX||(!dst&&nd)||(!src&&ns))fatal("invalid descriptor ranges");
    uint64_t dn=0,sn=0;
    for(UINT i=0;i<nd;i++)dn+=ds?ds[i]:1;
    for(UINT i=0;i<ns;i++)sn+=ss?ss[i]:1;
    if(dn!=sn||dn>WH_DESCRIPTOR_MAX)fatal("descriptor copy length");
    if(!dn)return;
    /* One contiguous range needs no snapshot or target-pointer allocation.
       Resolve both complete spans before mutating anything. Opaque heap
       handles are monotonic, disjoint, and spaced by the same 32-byte stride.
       Reverse traversal preserves the original snapshot semantics when the
       destination starts inside the source; forward traversal handles the
       opposite overlap. Exact self-copies perform no reference operations. */
    if(nd==1&&ns==1){
        Descriptor *target=descriptor_span(d,type,dst[0].ptr,(UINT)dn);
        Descriptor *source=descriptor_span(d,type,src[0].ptr,(UINT)dn);
        if(!target||!source)fatal("invalid contiguous descriptor range");
        if(target==source)return;
        if(dst[0].ptr>src[0].ptr&&dst[0].ptr-src[0].ptr<dn*32){
            for(size_t i=(size_t)dn;i>0;i--)store_descriptor(target+i-1,source[i-1]);
        }else{
            for(size_t i=0;i<dn;i++)store_descriptor(target+i,source[i]);
        }
        return;
    }
    Descriptor *snapshot=calloc((size_t)dn,sizeof(*snapshot));Descriptor **targets=calloc((size_t)dn,sizeof(*targets));
    if(!snapshot||!targets)fatal("descriptor copy allocation");
    size_t at=0;
    for(UINT i=0;i<nd;i++){
        UINT n=ds?ds[i]:1;if(!n)continue;
        Descriptor *p=descriptor_span(d,type,dst[i].ptr,n);if(!p)fatal("descriptor destination range");
        for(UINT j=0;j<n;j++)targets[at++]=p+j;
    }
    at=0;
    for(UINT i=0;i<ns;i++){
        UINT n=ss?ss[i]:1;if(!n)continue;
        Descriptor *p=descriptor_span(d,type,src[i].ptr,n);if(!p)fatal("descriptor source range");
        for(UINT j=0;j<n;j++){snapshot[at]=p[j];if(snapshot[at].resource)addref(&snapshot[at].resource->obj);at++;}
    }
    /* Every snapshot already owns a resource reference. Transfer it to
       the destination rather than acquiring and dropping a second one.
       Repeated destination slots remain ordered exactly as before. */
    for(size_t i=0;i<dn;i++){
        if(targets[i]->resource)release(&targets[i]->resource->obj);
        *targets[i]=snapshot[i];
    }
    free(targets);free(snapshot);
}
static void WINAPI copy_descriptors_simple(Device *d,UINT n,D3D12_CPU_DESCRIPTOR_HANDLE dst,D3D12_CPU_DESCRIPTOR_HANDLE src,D3D12_DESCRIPTOR_HEAP_TYPE type){
    copy_descriptors(d,1,&dst,&n,1,&src,&n,type);
}
static int image_record(List *l,Resource *image,Resource *buffer,const uint64_t *words,D3D12_RESOURCE_STATES before,D3D12_RESOURCE_STATES after){
    if(l->phase==FRESH){
        if(l->allocator->recording||l->generation!=l->allocator->generation){l->error=E_FAIL;return 0;}
        l->phase=OPEN;l->allocator->recording=1;
    }
    int direct=l->allocator->type==D3D12_COMMAND_LIST_TYPE_DIRECT;
    int copy=l->allocator->type==D3D12_COMMAND_LIST_TYPE_COPY&&words[0]!=1&&words[0]!=3;
    if(l->phase!=OPEN||FAILED(l->error)||(!direct&&!copy)||l->image_count>=64||l->ordered_count>=192){l->error=E_NOTIMPL;return 0;}
    l->ordered[l->ordered_count++]=(uint8_t)(128+l->image_count);
    ImageOp *op=&l->images[l->image_count++];op->image=image;op->buffer=buffer;op->pipeline=NULL;memcpy(op->words,words,48);op->before=before;op->after=after;
    addref(&image->obj);if(buffer)addref(&buffer->obj);return 1;
}
static int state_recording(List *l,int compute){
    if(l->phase==FRESH){
        if(l->allocator->recording||l->generation!=l->allocator->generation){l->error=E_FAIL;return 0;}
        l->phase=OPEN;l->allocator->recording=1;
    }
    int direct=l->allocator->type==D3D12_COMMAND_LIST_TYPE_DIRECT;
    if(l->phase!=OPEN||FAILED(l->error)||(!direct&&(!compute||l->allocator->type!=D3D12_COMMAND_LIST_TYPE_COMPUTE))||(compute&&!l->obj.parent->compute_enabled)){l->error=E_NOTIMPL;return 0;}
    return 1;
}
static int graphics_recording(List *l){return state_recording(l,0);}
static void WINAPI bind_descriptor_heaps(List *l,UINT n,Heap *const *heaps){
    if(!state_recording(l,l->allocator->type==D3D12_COMMAND_LIST_TYPE_COMPUTE))return;
    if(n>2||(!heaps&&n)){l->error=E_INVALIDARG;return;}
    Heap *next[2]={NULL,NULL};
    for(UINT i=0;i<n;i++){
        Heap *h=heaps[i];
        if(!child(h?&h->obj:NULL,l->obj.parent,HEAP)||h->desc.Flags!=D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE||
           (h->desc.Type!=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV&&h->desc.Type!=D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER)||next[h->desc.Type]){
            l->error=E_INVALIDARG;return;
        }
        next[h->desc.Type]=h;
    }
    if(next[0]!=l->bound_heaps[0]&&l->compute_root&&l->compute_root->inline_abi){
        for(unsigned i=0;i<l->compute_root->layout[0];i++){
            uint32_t p=l->compute_root->layout[2+i];if((p>>16)==0)l->args.mask&=~(1u<<((p>>8)&255));
        }
        l->args.table_handle=0;
    }
    for(unsigned i=0;i<2;i++)if(next[i])addref(&next[i]->obj);
    for(unsigned i=0;i<2;i++){if(l->bound_heaps[i])release(&l->bound_heaps[i]->obj);l->bound_heaps[i]=next[i];}
}
static void WINAPI unimplemented_table(List *l,UINT index,D3D12_GPU_DESCRIPTOR_HANDLE handle){
    (void)index;(void)handle;
    if(state_recording(l,l->allocator->type==D3D12_COMMAND_LIST_TYPE_COMPUTE))l->error=E_NOTIMPL;
}
static void WINAPI bind_pipeline(List *l,Pipeline *p){
    if(!child(p?&p->obj:NULL,l->obj.parent,PIPELINE)){l->error=E_INVALIDARG;return;}
    if(!state_recording(l,p->compute))return;
    addref(&p->obj);if(l->pipeline)release(&l->pipeline->obj);l->pipeline=p;
}
static void WINAPI bind_root(List *l,Root *r){
    if(!graphics_recording(l))return;
    if(!child(r?&r->obj:NULL,l->obj.parent,ROOT)||r->compute){l->error=E_INVALIDARG;return;}
    addref(&r->obj);if(l->root)release(&l->root->obj);l->root=r;l->mask=0;
}
static void WINAPI bind_compute_root(List *l,Root *r){
    if(!state_recording(l,1))return;
    if(!child(r?&r->obj:NULL,l->obj.parent,ROOT)||!r->compute){l->error=E_INVALIDARG;return;}
    if(l->compute_root==r)return;
    addref(&r->obj);if(l->compute_root)release(&l->compute_root->obj);l->compute_root=r;if(l->uav)release(&l->uav->obj);l->uav=NULL;clear_args(&l->args);
}
static int inline_param(List *l,UINT index,unsigned kind,unsigned *start,unsigned *count){
    Root *r=l->compute_root;
    if(!r||!r->inline_abi||index>=r->layout[0])return 0;
    uint32_t p=r->layout[2+index];*start=(p>>8)&255;*count=p&255;
    return (p>>16)==kind&&*start>=4&&*count&&*start+*count<=r->layout[1];
}
static void WINAPI bind_compute_table(List *l,UINT index,D3D12_GPU_DESCRIPTOR_HANDLE handle){
    if(!l->obj.parent->buffer_tables){unimplemented_table(l,index,handle);return;}
    if(!state_recording(l,1))return;
    unsigned start=0,count=0;Heap *h=l->bound_heaps[0];
    if(!inline_param(l,index,0,&start,&count)||count!=1||!h||
       handle.ptr<gpu_handle(h)||(handle.ptr-gpu_handle(h))%32||
       (handle.ptr-gpu_handle(h))/32>=h->desc.NumDescriptors){l->error=E_INVALIDARG;return;}
    l->args.table_handle=handle.ptr;l->args.mask|=1u<<start;
}
static HRESULT capture_compute_table(List *l,Resource **snapshot,Resource **backing){
    Heap *h=l->bound_heaps[0];uint64_t handle=l->args.table_handle;
    if(!h||handle<gpu_handle(h)||(handle-gpu_handle(h))%32||
       (handle-gpu_handle(h))/32>=h->desc.NumDescriptors)return E_INVALIDARG;
    Descriptor *v=&h->slots[(handle-gpu_handle(h))/32];
    if(v->kind!=VIEW_UAV||!v->resource||v->data.uav.Format!=DXGI_FORMAT_R32_TYPELESS||
       v->data.uav.Buffer.Flags!=D3D12_BUFFER_UAV_FLAG_RAW||v->data.uav.Buffer.StructureByteStride||
       v->resource->mapped)return E_INVALIDARG;
    uint64_t offset=v->data.uav.Buffer.FirstElement*4,n=(uint64_t)v->data.uav.Buffer.NumElements*4;
    Resource *r=calloc(1,sizeof(*r));if(!r)return E_OUTOFMEMORY;
    uint8_t input[24],output[8];wh_put64(input,v->resource->id);wh_put64(input+8,offset);wh_put64(input+16,n);
    HRESULT hr=status(wh_rpc_call(&l->obj.parent->rpc,44,input,sizeof(input),output,sizeof(output)));
    if(FAILED(hr)){free(r);return hr;}
    init_obj(&r->obj,res_vt,RES,l->obj.parent);r->id=wh_get64(output);r->placed=1;r->desc.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER;r->desc.Width=32;
    *snapshot=r;*backing=v->resource;addref(&(*backing)->obj);return S_OK;
}
static void compute_view(List *l,UINT index,uint64_t address,unsigned kind){
    if(!state_recording(l,1))return;
    if(!l->compute_root){l->error=E_INVALIDARG;return;}
    unsigned start=0,count=0;uint64_t align=kind==2?256:4;
    int in=l->compute_root->inline_abi;
    if((in&&!inline_param(l,index,kind,&start,&count))||(!in&&(kind!=4||index))||address%align){l->error=E_INVALIDARG;return;}
    uint64_t minimum=in?(kind==2?256:4):256;
    Resource *r=wh_va_find(&l->obj.parent->va_index,address,minimum);
    if(!r||(kind==4&&r->desc.Flags!=D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)){l->error=E_INVALIDARG;return;}
    addref(&r->obj);
    if(in){
        if(l->args.views[start])release(&l->args.views[start]->obj);
        l->args.views[start]=r;l->args.offsets[start]=address-r->va;l->args.mask|=3u<<start;
    }else{if(l->uav)release(&l->uav->obj);l->uav=r;l->uav_offset=address-r->va;}
}
static void WINAPI bind_uav(List *l,UINT index,uint64_t address){compute_view(l,index,address,4);}
static void WINAPI bind_cbv(List *l,UINT index,uint64_t address){compute_view(l,index,address,2);}
static void WINAPI bind_srv(List *l,UINT index,uint64_t address){compute_view(l,index,address,3);}
static void WINAPI compute_constants(List *l,UINT index,UINT count,const void *data,UINT offset){
    if(!state_recording(l,1))return;
    unsigned start=0,n=0;
    if(!inline_param(l,index,1,&start,&n)||!data||!count||offset>n||count>n-offset){l->error=E_INVALIDARG;return;}
    memcpy(l->args.values+start+offset,data,count*4);
    l->args.mask|=((1u<<count)-1)<<(start+offset);
}
static void WINAPI compute_constant(List *l,UINT index,UINT value,UINT offset){compute_constants(l,index,1,&value,offset);}
static int root_equal(const Root *a,const Root *b){return a&&b&&a->compute==b->compute&&a->len==b->len&&!memcmp(a->bytes,b->bytes,a->len);}
/* Allocate only when a list actually records compute work. Reset releases
 * every retained object but keeps the bounded raw storage for reuse. */
static int reserve_dispatch(List *l){
    if(l->dispatch_count<l->dispatch_capacity)return 1;
    if(l->dispatch_capacity>=64)return 0;
    unsigned capacity=l->dispatch_capacity?l->dispatch_capacity*2:4;
    ComputeDispatch *next=realloc(l->dispatches,capacity*sizeof(*next));
    if(!next)return 0;
    l->dispatches=next;l->dispatch_capacity=capacity;return 1;
}
static void WINAPI dispatch_compute(List *l,UINT x,UINT y,UINT z){
    if(!state_recording(l,1))return;
    if(x!=1||y!=1||z!=1||!l->pipeline||!l->pipeline->compute||!root_equal(l->pipeline->root,l->compute_root)){l->error=E_NOTIMPL;return;}
    if(l->dispatch_count==64||l->ordered_count>=192){l->error=E_INVALIDARG;return;}
    if(l->compute_root->inline_abi){
        uint32_t required=((1u<<l->compute_root->layout[1])-1)&~15u;
        if(l->args.mask!=required){l->error=E_INVALIDARG;return;}
    }else if(!l->uav){l->error=E_INVALIDARG;return;}
    if(!reserve_dispatch(l)){l->error=E_OUTOFMEMORY;return;}
    Resource *snapshot=NULL,*backing=NULL;unsigned table_start=0;
    if(l->compute_root->inline_abi)for(unsigned i=0;i<l->compute_root->layout[0];i++){
        uint32_t p=l->compute_root->layout[2+i];if((p>>16)==0){
            table_start=(p>>8)&255;
            HRESULT hr=capture_compute_table(l,&snapshot,&backing);
            if(FAILED(hr)){l->error=hr;return;}
        }
    }
    l->ordered[l->ordered_count++]=(uint8_t)(64+l->dispatch_count);
    addref(&l->pipeline->obj);if(l->uav)addref(&l->uav->obj);
    ComputeDispatch *c=&l->dispatches[l->dispatch_count++];*c=(ComputeDispatch){.pipeline=l->pipeline,.uav=l->uav,.offset=l->uav_offset};
    if(l->compute_root->inline_abi){c->args=l->args;for(unsigned i=0;i<32;i++)if(c->args.views[i])addref(&c->args.views[i]->obj);if(snapshot){c->args.views[table_start]=snapshot;c->args.table_backing=backing;}}
}
static void WINAPI constants(List *l,UINT index,UINT count,const void *data,UINT offset){
    if(!graphics_recording(l))return;
    if(!l->root||index||!count||!data||offset>4||count>4-offset){l->error=E_INVALIDARG;return;}
    memcpy(l->constants+offset,data,count*4);l->mask|=((1u<<count)-1)<<offset;
}
static void WINAPI topology(List *l,UINT type){
    if(!graphics_recording(l))return;
    if(type!=4){l->error=E_NOTIMPL;return;}l->topology=type;
}
static void WINAPI viewport(List *l,UINT n,const D3D12_VIEWPORT *v){
    if(!graphics_recording(l))return;
    if(n!=1||!v){l->error=E_NOTIMPL;return;}l->viewport=*v;l->has_viewport=1;
}
static void WINAPI scissors(List *l,UINT n,const RECT *r){
    if(!graphics_recording(l))return;
    if(n!=1||!r){l->error=E_NOTIMPL;return;}l->scissor=*r;l->has_scissor=1;
}
static void WINAPI targets(List *l,UINT n,const D3D12_CPU_DESCRIPTOR_HANDLE *handles,BOOL contiguous,const D3D12_CPU_DESCRIPTOR_HANDLE *depth){
    (void)contiguous;if(!graphics_recording(l))return;
    if(n!=1||!handles||depth){l->error=E_NOTIMPL;return;}
    Resource **r=rtv_slot(l->obj.parent,handles[0].ptr);if(!r||!*r){l->error=E_INVALIDARG;return;}
    addref(&(*r)->obj);if(l->target)release(&l->target->obj);l->target=*r;
}
static void WINAPI draw(List *l,UINT vertices,UINT instances,UINT first,UINT instance){
    if(!graphics_recording(l))return;
    if(vertices!=3||instances!=1||first||instance||!l->pipeline||l->pipeline->compute||!root_equal(l->pipeline->root,l->root)||
       !l->target||l->pipeline->format!=l->target->desc.Format||l->topology!=4||l->mask!=15||!l->has_viewport||!l->has_scissor){l->error=E_NOTIMPL;return;}
    D3D12_VIEWPORT v=l->viewport;RECT r=l->scissor;
    if(v.TopLeftX!=0||v.TopLeftY!=0||v.Width!=(float)l->target->desc.Width||v.Height!=(float)l->target->desc.Height||
       v.MinDepth!=0||v.MaxDepth!=1||r.left<0||r.top<0||r.right<=r.left||r.bottom<=r.top||
       (uint64_t)r.right>l->target->desc.Width||(uint64_t)r.bottom>l->target->desc.Height){l->error=E_INVALIDARG;return;}
    for(unsigned i=0;i<4;i++)if(l->constants[i]!=0&&l->constants[i]!=0x3f800000){l->error=E_NOTIMPL;return;}
    uint64_t rect=(uint64_t)r.left|((uint64_t)r.top<<16)|((uint64_t)(r.right-r.left)<<32)|((uint64_t)(r.bottom-r.top)<<48);
    uint64_t words[6]={3,l->target->id,l->pipeline->id,l->constants[0]|((uint64_t)l->constants[1]<<32),l->constants[2]|((uint64_t)l->constants[3]<<32),rect};
    if(image_record(l,l->target,NULL,words,D3D12_RESOURCE_STATE_RENDER_TARGET,D3D12_RESOURCE_STATE_RENDER_TARGET)){
        addref(&l->pipeline->obj);l->images[l->image_count-1].pipeline=l->pipeline;
    }
}
static void WINAPI clear_rtv(List *l,D3D12_CPU_DESCRIPTOR_HANDLE handle,const FLOAT *color,UINT count,const RECT *rects){
    Resource **slot=rtv_slot(l->obj.parent,handle.ptr);
    if(!slot||!*slot||!color||count||rects){l->error=E_INVALIDARG;return;}
    uint64_t words[6]={1,(*slot)->id,0,0,0,0};
    for(unsigned i=0;i<4;i++){uint32_t bits;memcpy(&bits,&color[i],4);if(!(color[i]>=0&&color[i]<=1)){l->error=E_INVALIDARG;return;}words[i+2]=bits;}
    image_record(l,*slot,NULL,words,D3D12_RESOURCE_STATE_RENDER_TARGET,D3D12_RESOURCE_STATE_RENDER_TARGET);
}
static void WINAPI transition(List *l,UINT count,const D3D12_RESOURCE_BARRIER *barriers){
    if(!count)return;
    if(!barriers||count>64){l->error=E_INVALIDARG;return;}
    for(UINT i=0;i<count;i++){
        const D3D12_RESOURCE_BARRIER *b=&barriers[i];
        if(b->Type!=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION||b->Flags!=D3D12_RESOURCE_BARRIER_FLAG_NONE){l->error=E_NOTIMPL;return;}
        Resource *r=(Resource *)b->Transition.pResource;
        D3D12_RESOURCE_STATES before=b->Transition.StateBefore,after=b->Transition.StateAfter;
        if(!child(r?&r->obj:NULL,l->obj.parent,RES)||r->desc.Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE2D||
           (b->Transition.Subresource!=0&&b->Transition.Subresource!=D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES)||
           before==after||
           !texture_state(before,(r->desc.Flags&D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET)!=0)||
           !texture_state(after,(r->desc.Flags&D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET)!=0)||
           ((before==D3D12_RESOURCE_STATE_RENDER_TARGET||after==D3D12_RESOURCE_STATE_RENDER_TARGET)&&
            (l->allocator->type!=D3D12_COMMAND_LIST_TYPE_DIRECT||!(r->desc.Flags&D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET)))){l->error=E_NOTIMPL;return;}
        uint64_t words[6]={0};if(!image_record(l,r,NULL,words,before,after))return;
    }
}
static int texture_footprint(const Resource *image,const Resource *buffer,const D3D12_PLACED_SUBRESOURCE_FOOTPRINT *p){
    unsigned bytes=color_texel(image->desc.Format);
    return bytes&&buffer->desc.Dimension==D3D12_RESOURCE_DIMENSION_BUFFER&&!buffer->backing&&
        p->Footprint.Format==image->desc.Format&&p->Footprint.Width==image->desc.Width&&p->Footprint.Height==image->desc.Height&&
        p->Footprint.Depth==1&&p->Offset%512==0&&p->Footprint.RowPitch%256==0&&p->Footprint.RowPitch>=image->desc.Width*bytes&&
        range(buffer,p->Offset,(uint64_t)p->Footprint.RowPitch*(image->desc.Height-1)+image->desc.Width*bytes);
}
static void WINAPI copy_texture(List *l,const D3D12_TEXTURE_COPY_LOCATION *dst,UINT x,UINT y,UINT z,const D3D12_TEXTURE_COPY_LOCATION *src,const D3D12_BOX *region){
    if(!src||!dst||x||y||z||region){l->error=E_NOTIMPL;return;}
    Resource *a=(Resource *)src->pResource,*b=(Resource *)dst->pResource;
    if(!child(a?&a->obj:NULL,l->obj.parent,RES)||!child(b?&b->obj:NULL,l->obj.parent,RES)||a==b){l->error=E_INVALIDARG;return;}
    if(src->Type==D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX&&src->SubresourceIndex==0&&a->desc.Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D){
        if(dst->Type==D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT){
            const D3D12_PLACED_SUBRESOURCE_FOOTPRINT *p=&dst->PlacedFootprint;
            if((b->heap.Type!=D3D12_HEAP_TYPE_READBACK&&!b->placed)||!texture_footprint(a,b,p)){l->error=E_INVALIDARG;return;}
            uint64_t words[6]={2,a->id,b->id,p->Offset,p->Footprint.RowPitch,0};
            image_record(l,a,b,words,D3D12_RESOURCE_STATE_COPY_SOURCE,D3D12_RESOURCE_STATE_COPY_SOURCE);return;
        }
        if(dst->Type==D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX&&dst->SubresourceIndex==0&&b->desc.Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D&&
           a->desc.Format==b->desc.Format&&a->desc.Width==b->desc.Width&&a->desc.Height==b->desc.Height){
            uint64_t words[6]={5,b->id,a->id,0,0,0};
            image_record(l,b,a,words,D3D12_RESOURCE_STATE_COPY_DEST,D3D12_RESOURCE_STATE_COPY_DEST);return;
        }
    }
    if(src->Type==D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT&&dst->Type==D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX&&dst->SubresourceIndex==0&&b->desc.Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D){
        const D3D12_PLACED_SUBRESOURCE_FOOTPRINT *p=&src->PlacedFootprint;
        if((a->heap.Type!=D3D12_HEAP_TYPE_UPLOAD&&!a->placed)||!texture_footprint(b,a,p)){l->error=E_INVALIDARG;return;}
        uint64_t words[6]={4,b->id,a->id,p->Offset,p->Footprint.RowPitch,0};
        image_record(l,b,a,words,D3D12_RESOURCE_STATE_COPY_DEST,D3D12_RESOURCE_STATE_COPY_DEST);return;
    }
    l->error=E_NOTIMPL;
}
static size_t validate_images(UINT count,List *const *lists,Resource **resources,D3D12_RESOURCE_STATES *states){
    size_t used=0,n=0;
    for(UINT i=0;i<count;i++)for(unsigned j=0;j<lists[i]->image_count;j++){
        ImageOp *op=&lists[i]->images[j];size_t k=0;
        while(k<used&&resources[k]!=op->image)k++;
        if(k==used){if(used==256)fatal("too many image resources");resources[used]=op->image;states[used++]=op->image->state;}
        if(states[k]!=op->before||(op->buffer&&(op->buffer->mapped||!resource_resident(op->buffer))))fatal("image state or mapping mismatch");
        if(op->words[0]==5){
            Resource *src=op->buffer;size_t s=0;while(s<used&&resources[s]!=src)s++;
            if(s==used){if(used==256)fatal("too many image resources");resources[used]=src;states[used++]=src->state;}
            if(states[s]!=D3D12_RESOURCE_STATE_COPY_SOURCE)fatal("source image state mismatch");
        }
        states[k]=op->after;if(op->words[0]&&++n>256)fatal("image batch limit");
    }
    return used;
}
static size_t record_size(unsigned kind){return kind==38?24:kind==21?48:40;}
static void execute_ordered(Queue *queue,UINT count,List *const *lists){
    Device *d=queue->obj.parent;
    Resource *resources[256];D3D12_RESOURCE_STATES states[256];
    size_t used=validate_images(count,lists,resources,states);
    size_t total_dispatch=0,total_copy=0,total_image=0,inline_count=0;
    for(UINT i=0;i<count;i++){
        List *l=lists[i];total_dispatch+=l->dispatch_count;total_copy+=l->count;total_image+=l->image_count;
        if(l->ordered_count!=l->dispatch_count+l->count+l->image_count||total_dispatch>64||total_copy>4096)fatal("invalid ordered submission size");
        for(unsigned j=0;j<l->dispatch_count;j++){
            ComputeDispatch *c=&l->dispatches[j];if(c->uav&&c->uav->mapped)fatal("mapped compute UAV");
            if(c->pipeline->root->inline_abi){inline_count++;for(unsigned k=0;k<32;k++)if(c->args.views[k]&&c->args.views[k]->mapped)fatal("mapped inline resource");if(c->args.table_backing&&c->args.table_backing->mapped)fatal("mapped table backing");}
        }
        for(unsigned j=0;j<l->count;j++)if(l->copies[j].src->backing||l->copies[j].dst->backing)fatal("XMem mixed copy unsupported");
    }
    // Mixed operations travel as one ordered wire packet. The host
    // validates all records and submits one native command buffer.
    unsigned kinds=(total_dispatch!=0)+(total_copy!=0)+(total_image!=0);
    int asynchronous=d->async_compute&&queue->type==D3D12_COMMAND_LIST_TYPE_COMPUTE&&total_dispatch&&!total_image;
    if(kinds>1||inline_count||asynchronous){
        size_t capacity=total_dispatch+total_copy+total_image+32*inline_count;
        // Call-local storage: no queue-shared scratch or new lock ordering.
        // Every transmitted record, including unused wire words, is zeroed.
        uint8_t local[4096];
        size_t bytes=capacity*56;
        uint8_t *packet=bytes<=sizeof(local)?local:malloc(bytes);
        if(!packet)fatal("ordered packet allocation");
        memset(packet,0,bytes);
        size_t n=0;unsigned previous=0,groups=0;
        for(UINT i=0;i<count;i++)for(unsigned j=0;j<lists[i]->ordered_count;j++){
            List *l=lists[i];unsigned op=l->ordered[j],kind=op>=128?21:op>=64?38:16;
            if(kind==21&&!l->images[op-128].words[0])continue;
            if(kind==38&&l->dispatches[op-64].pipeline->root->inline_abi)kind=42;
            if(kind!=previous){groups++;previous=kind;}
            uint8_t *p=packet+n*56;wh_put64(p,kind);p+=8;
            if(kind==42){
                ComputeDispatch *c=&l->dispatches[op-64];wh_put64(p,c->pipeline->id);
                for(unsigned k=0;k<32;k++){
                    uint8_t *arg=packet+(++n)*56;wh_put64(arg,43);
                    if(c->args.views[k]){wh_put64(arg+8,c->args.views[k]->id);wh_put64(arg+16,c->args.offsets[k]);}
                    wh_put64(arg+24,c->args.values[k]);
                }
            }else if(kind==38){
                ComputeDispatch *c=&l->dispatches[op-64];wh_put64(p,c->pipeline->id);wh_put64(p+8,c->uav->id);wh_put64(p+16,c->offset);
            }else if(kind==21){
                ImageOp *c=&l->images[op-128];for(unsigned v=0;v<6;v++)wh_put64(p+8*v,c->words[v]);
            }else{
                Copy *c=&l->copies[op];wh_put64(p,c->src->id);wh_put64(p+8,c->so);wh_put64(p+16,c->dst->id);wh_put64(p+24,c->doff);wh_put64(p+32,c->n);
            }
            n++;
        }
        uint8_t reply[8];
        int32_t rc=n?wh_rpc_call(&d->rpc,asynchronous?59:40,packet,n*56,asynchronous?reply:NULL,asynchronous?sizeof(reply):0):0;
        if(packet!=local)free(packet);
        if(rc)fatal("native unified batch failed");
        for(size_t k=0;k<used;k++)resources[k]->state=states[k];
        if(queue->type==D3D12_COMMAND_LIST_TYPE_COMPUTE)printf("V06 MIXED COMPUTE dispatches=%llu copies=%llu groups=%u\n",(unsigned long long)total_dispatch,(unsigned long long)total_copy,groups);
        if(queue->type==D3D12_COMMAND_LIST_TYPE_DIRECT)printf("V06 MIXED DIRECT dispatches=%llu copies=%llu image_ops=%llu groups=%u\n",(unsigned long long)total_dispatch,(unsigned long long)total_copy,(unsigned long long)total_image,groups);
        queue->ticket=asynchronous&&n?wh_get64(reply):0;return;
    }
    uint8_t b[256*48];size_t n=0;unsigned kind=0,groups=0;
    for(UINT i=0;i<count;i++)for(unsigned j=0;j<lists[i]->ordered_count;j++){
        List *l=lists[i];unsigned op=l->ordered[j],next_kind=op>=128?21:op>=64?38:16;
        // Guest layout-only transitions are already validated; the native
        // image engine tracks and emits actual Vulkan layout dependencies.
        if(next_kind==21&&!l->images[op-128].words[0])continue;
        if(n&&(kind!=next_kind||n==(kind==21?256:64))){
            if(wh_rpc_call(&d->rpc,kind,b,n*record_size(kind),NULL,0))fatal("native ordered batch failed");
            n=0;groups++;
        }
        kind=next_kind;uint8_t *p=b+n*record_size(kind);
        if(kind==38){
            ComputeDispatch *c=&l->dispatches[op-64];
            wh_put64(p,c->pipeline->id);wh_put64(p+8,c->uav->id);wh_put64(p+16,c->offset);
        }else if(kind==21){
            ImageOp *c=&l->images[op-128];for(unsigned v=0;v<6;v++)wh_put64(p+v*8,c->words[v]);
        }else{
            Copy *c=&l->copies[op];
            wh_put64(p,c->src->id);wh_put64(p+8,c->so);wh_put64(p+16,c->dst->id);wh_put64(p+24,c->doff);wh_put64(p+32,c->n);
        }
        n++;
    }
    if(n){if(wh_rpc_call(&d->rpc,kind,b,n*record_size(kind),NULL,0))fatal("native ordered batch failed");groups++;}
    for(size_t k=0;k<used;k++)resources[k]->state=states[k];
    if(total_copy&&queue->type==D3D12_COMMAND_LIST_TYPE_COMPUTE)printf("V06 MIXED COMPUTE dispatches=%llu copies=%llu groups=%u\n",(unsigned long long)total_dispatch,(unsigned long long)total_copy,groups);
    if(total_dispatch&&queue->type==D3D12_COMMAND_LIST_TYPE_DIRECT)printf("V06 MIXED DIRECT dispatches=%llu copies=%llu image_ops=%llu groups=%u\n",(unsigned long long)total_dispatch,(unsigned long long)total_copy,(unsigned long long)total_image,groups);
    queue->ticket=0;
}
static int virtual_batch_live(UINT count,List *const *lists){
    for(UINT i=0;i<count;i++)for(unsigned j=0;j<lists[i]->count;j++){
        Copy *c=&lists[i]->copies[j];
        if(!backing_live(c->src)||!backing_live(c->dst))return 0;
    }
    return 1;
}
static void execute_now(Queue *queue,UINT count,List *const *lists){
    Obj *q=&queue->obj;
    if(count==0)return;
    if(count>64||!lists)fatal("invalid queue submission");
    for(UINT i=0;i<count;i++){
        List *l=lists[i];
        if(!child(l?&l->obj:NULL,q->parent,LIST)||l->phase!=CLOSED||FAILED(l->error)||
           l->generation!=l->allocator->generation||l->allocator->type!=queue->type)fatal("unclosed, invalid or stale list");
        for(unsigned j=0;j<l->count;j++){
            Copy *c=&l->copies[j];
            if(c->src->mapped||c->dst->mapped||!resource_resident(c->src)||!resource_resident(c->dst))fatal("mapped or nonresident resource in queue submission");
            if(!sparse_range(c->src,c->so,c->n)||!sparse_range(c->dst,c->doff,c->n))fatal("unmapped sparse range in queue submission");
        }
    }
    if(queue->type!=D3D12_COMMAND_LIST_TYPE_COPY){execute_ordered(queue,count,lists);return;}
    for(UINT i=0;i<count;i++)if(lists[i]->image_count){execute_ordered(queue,count,lists);return;}
    int virtual_used=0,writeback=0;
    for(UINT i=0;i<count;i++)for(unsigned j=0;j<lists[i]->count;j++){
        Copy *c=&lists[i]->copies[j];
        if(c->src->backing){virtual_used=1;if(!backing_live(c->src))fatal("retired guest backing");}
        if(c->dst->backing){
            virtual_used=writeback=1;
            WhBacking dest_lease={0},source_lease={0};
            WhBackingRun runs[WH_MAX_RUNS];uint32_t n=WH_MAX_RUNS;
            if(FAILED(writable_projection(c->dst,c->doff,c->n,&dest_lease,runs,&n)))fatal("invalid writable guest backing");
            // Compare real backing intervals while both access leases are held.
            if(c->src->backing){
                WhBackingRun source[WH_MAX_RUNS];uint32_t m=WH_MAX_RUNS;
                if(FAILED(project_virtual(c->src,c->so,c->n,&source_lease,source,&m))){wh_backing_release(&dest_lease);fatal("invalid source backing");}
                int overlap=0;
                for(uint32_t a=0;a<n;a++)for(uint32_t b=0;b<m;b++)
                    if(runs[a].address<source[b].address+source[b].bytes&&source[b].address<runs[a].address+runs[a].bytes)overlap=1;
                wh_backing_release(&source_lease);
                if(overlap){wh_backing_release(&dest_lease);fatal("overlapping XMem copy");}
            }
            wh_backing_release(&dest_lease);
        }
    }
    if(writeback){
        // A following source may alias a prior destination. Preserve copy
        // order by importing at point of use and publishing after each GPU
        // completion, never by snapshotting all sources at batch start.
        if(!virtual_batch_live(count,lists))fatal("guest backing invalidated before submit");
        for(UINT i=0;i<count;i++)for(unsigned j=0;j<lists[i]->count;j++){
            Copy *c=&lists[i]->copies[j];
            if(c->src->backing&&FAILED(upload_virtual(c->src,c->so,c->n)))fatal("guest backing snapshot failed");
            uint8_t b[40];wh_put64(b,c->src->id);wh_put64(b+8,c->so);wh_put64(b+16,c->dst->id);wh_put64(b+24,c->doff);wh_put64(b+32,c->n);
            if(wh_rpc_call(&q->parent->rpc,16,b,sizeof(b),NULL,0))fatal("native ordered XMem copy failed");
            if(c->dst->backing&&FAILED(download_virtual(c->dst,c->doff,c->n)))fatal("guest backing writeback failed");
            if(!backing_live(c->src)||!backing_live(c->dst))fatal("guest backing invalidated during submit");
        }
        if(!virtual_batch_live(count,lists))fatal("guest backing invalidated during submit");
        queue->ticket=0;return;
    }
    for(UINT i=0;i<count;i++)for(unsigned j=0;j<lists[i]->count;j++){
        Copy *c=&lists[i]->copies[j];
        if(c->src->backing&&FAILED(upload_virtual(c->src,c->so,c->n)))fatal("guest backing snapshot failed");
    }
    if(virtual_used&&!virtual_batch_live(count,lists))fatal("guest backing invalidated before submit");
    size_t total=0;for(UINT i=0;i<count;i++)total+=lists[i]->count;
    if(!total)return;
    uint8_t local[64*40];
    uint8_t *batch=total<=64?local:malloc(total*40);if(!batch)fatal("copy batch allocation");
    size_t next=0;
    for(UINT i=0;i<count;i++)for(unsigned j=0;j<lists[i]->count;j++){
        Copy *c=&lists[i]->copies[j];uint8_t *b=batch+next;next+=40;
        wh_put64(b,c->src->id);wh_put64(b+8,c->so);wh_put64(b+16,c->dst->id);wh_put64(b+24,c->doff);wh_put64(b+32,c->n);
    }
    int32_t rc;
    if(q->parent->async_copy&&!virtual_used){
        uint8_t result[8];rc=wh_rpc_call(&q->parent->rpc,32,batch,total*40,result,8);
        if(!rc)queue->ticket=wh_get64(result);
    }else{rc=wh_rpc_call(&q->parent->rpc,16,batch,total*40,NULL,0);queue->ticket=0;}
    if(batch!=local)free(batch);
    if(rc)fatal("native GPU copy batch failed");
    if(virtual_used&&!virtual_batch_live(count,lists))fatal("guest backing invalidated during submit");
}
static HRESULT fence_poll_ticket(void *ctx,uint64_t *value){
    Device *d=ctx;uint8_t result[8];
    HRESULT hr=status(wh_rpc_call(&d->rpc,4,NULL,0,result,sizeof(result)));
    if(SUCCEEDED(hr))*value=wh_get64(result);
    return hr;
}
static HRESULT fence_wait_ticket(void *ctx,uint64_t ticket){
    Device *d=ctx;uint8_t body[8];wh_put64(body,ticket);
    return status(wh_rpc_call(&d->rpc,33,body,sizeof(body),NULL,0));
}
static HRESULT WINAPI create_fence(Device *d,uint64_t initial,D3D12_FENCE_FLAGS flags,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12Fence,out);if(FAILED(hr))return hr;
    if(flags!=D3D12_FENCE_FLAG_NONE&&flags!=D3D12_FENCE_FLAG_SHARED)return E_NOTIMPL;
    Fence *f=calloc(1,sizeof(*f));if(!f)return E_OUTOFMEMORY;
    hr=wh_fence_create(&f->backing,&d->fence_domain,initial,flags==D3D12_FENCE_FLAG_SHARED);
    if(FAILED(hr)){free(f);return hr;}
    init_obj(&f->obj,fence_vt,FENCE,d);*out=f;return S_OK;
}
static uint64_t WINAPI completed(Fence *f){
    uint64_t value=0;
    if(FAILED(wh_fence_completed(&f->backing,fence_poll_ticket,f->obj.parent,&value)))
        fatal("native fence poll failed");
    return value;
}
static HRESULT scheduler_drain(Device *d);
static HRESULT WINAPI signal_fence(Fence *f,uint64_t n){
    AcquireSRWLockExclusive(&scheduler_lock);
    HRESULT hr=wh_fence_signal(&f->backing,fence_poll_ticket,f->obj.parent,0,n);
    if(SUCCEEDED(hr))hr=scheduler_drain(f->obj.parent);
    ReleaseSRWLockExclusive(&scheduler_lock);
    return hr;
}
/* Bounded asynchronous event registration, including targets not yet
 * signaled. A waiter owns a duplicated handle and retains its device.
 * No fence lock is held while waiting for a future signal or GPU ticket. */
#define WH_FENCE_EVENT_LIMIT 64
static volatile LONG wh_fence_event_workers;
typedef struct {
    Fence *f; HANDLE event; HMODULE module;
    WhFenceWaiter registration; WhFenceWait wait; void *ctx;
} FenceEvent;
static DWORD WINAPI fence_event_worker(void *arg){
    FenceEvent *w=arg;
    uint64_t ticket=0;
    HRESULT hr=wh_fence_await_assignment(&w->registration,&ticket);
    if(SUCCEEDED(hr))hr=wh_fence_finish_wait(&w->f->backing,w->wait,w->ctx,ticket);
    HANDLE event=w->event; HMODULE module=w->module;
    release(&w->f->obj);
    free(w);
    InterlockedDecrement(&wh_fence_event_workers);
    /* There is no asynchronous HRESULT return channel. Fail explicitly
       rather than falsely reporting completion or leaving a silent hang. */
    if(FAILED(hr))fatal("native fence event wait failed");
    if(!SetEvent(event))fatal("native fence event delivery failed");
    CloseHandle(event);
    if(module!=GetModuleHandleW(NULL))FreeLibraryAndExitThread(module,0);
    return 0;
}
static HRESULT fence_register_event(Fence *f,uint64_t n,HANDLE event,
                                     WhFencePoll poll,WhFenceWait wait,void *ctx){
    if(!event||event==INVALID_HANDLE_VALUE)return E_INVALIDARG;
    /* A satisfied value can use the immediate path. Otherwise register
       under the lock after acquiring ownership, including unknown targets. */
    uint64_t ticket=0;
    HRESULT hr=wh_fence_prepare_wait(&f->backing,poll,ctx,n,&ticket);
    if(FAILED(hr)&&hr!=E_NOTIMPL)return hr;
    if(SUCCEEDED(hr)&&!ticket)return SetEvent(event)?S_OK:wh_fence_error();
    if(InterlockedIncrement(&wh_fence_event_workers)>WH_FENCE_EVENT_LIMIT){
        InterlockedDecrement(&wh_fence_event_workers);return E_OUTOFMEMORY;
    }
    FenceEvent *w=calloc(1,sizeof(*w));
    if(!w){InterlockedDecrement(&wh_fence_event_workers);return E_OUTOFMEMORY;}
    if(!DuplicateHandle(GetCurrentProcess(),event,GetCurrentProcess(),&w->event,
                        EVENT_MODIFY_STATE,FALSE,0)){
        hr=wh_fence_error();goto fail;
    }
    /* Keep DLL code resident until the worker has exited, even if the
       application releases all wrappers and unloads the provider. */
    if(!GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
                           (LPCWSTR)&wh_fence_event_workers,&w->module)){
        hr=wh_fence_error();goto fail;
    }
    w->f=f;w->wait=wait;w->ctx=ctx;
    addref(&f->obj);
    /* Preserve a matching ticket seen by the initial probe, even if a
       different thread rewound the value during handle duplication. */
    if(SUCCEEDED(hr)&&ticket){
        InitializeConditionVariable(&w->registration.changed);
        w->registration.ready=1;w->registration.ticket=ticket;
    }else{
        hr=wh_fence_register_waiter(&f->backing,poll,ctx,n,&w->registration);
        if(FAILED(hr)){release(&f->obj);goto fail;}
    }
    HANDLE thread=CreateThread(NULL,0,fence_event_worker,w,0,NULL);
    if(!thread){hr=wh_fence_error();wh_fence_cancel_waiter(&w->registration);release(&f->obj);goto fail;}
    CloseHandle(thread);
    return S_OK;
fail:
    if(w->module&&w->module!=GetModuleHandleW(NULL))FreeLibrary(w->module);
    if(w->event)CloseHandle(w->event);
    free(w);
    InterlockedDecrement(&wh_fence_event_workers);
    return hr;
}
static HRESULT WINAPI on_completion(Fence *f,uint64_t n,HANDLE event){
    if(event)return fence_register_event(f,n,event,fence_poll_ticket,fence_wait_ticket,f->obj.parent);
    WhFenceWaiter registration;
    HRESULT hr=wh_fence_register_waiter(&f->backing,fence_poll_ticket,f->obj.parent,n,&registration);
    if(FAILED(hr))return hr;
    uint64_t ticket=0;
    hr=wh_fence_await_assignment(&registration,&ticket);
    if(SUCCEEDED(hr))hr=wh_fence_finish_wait(&f->backing,fence_wait_ticket,f->obj.parent,ticket);
    return hr;
}
/* Cooperative queue FIFO for wait-before-signal. Work blocked on an
 * unknown value never enters the native host. A queued copy/compute/graphics
 * list is snapshotted, including every owned reference. The host still has
 * one ordered native timeline; deferred submissions retire synchronously
 * before their snapshots are released. */
#define WH_DEFERRED_LIMIT 128u
enum { DEFER_WAIT,DEFER_SIGNAL,DEFER_EXECUTE };
struct DeferredOp {
    DeferredOp *next;
    unsigned kind,count;
    Fence *fence;
    uint64_t value,ticket;
    List *lists[];
};
static void retain_args(RootArgs *a){
    for(unsigned i=0;i<32;i++)if(a->views[i])addref(&a->views[i]->obj);
    if(a->table_backing)addref(&a->table_backing->obj);
}
static List *snapshot_list(List *l){
    List *s=malloc(sizeof(*s));if(!s)return NULL;
    *s=*l;s->dispatches=NULL;s->dispatch_capacity=l->dispatch_count;
    if(l->dispatch_count){
        s->dispatches=malloc((size_t)l->dispatch_count*sizeof(*s->dispatches));
        if(!s->dispatches){free(s);return NULL;}
        memcpy(s->dispatches,l->dispatches,(size_t)l->dispatch_count*sizeof(*s->dispatches));
    }
    init_obj(&s->obj,list_vt,LIST,l->obj.parent);
    addref(&s->allocator->obj);
    InterlockedIncrement(&s->allocator->deferred);
    for(unsigned i=0;i<2;i++)if(s->bound_heaps[i])addref(&s->bound_heaps[i]->obj);
    for(unsigned i=0;i<s->count;i++){addref(&s->copies[i].src->obj);addref(&s->copies[i].dst->obj);}
    for(unsigned i=0;i<s->image_count;i++){
        addref(&s->images[i].image->obj);
        if(s->images[i].buffer)addref(&s->images[i].buffer->obj);
        if(s->images[i].pipeline)addref(&s->images[i].pipeline->obj);
    }
    if(s->root)addref(&s->root->obj);
    if(s->compute_root)addref(&s->compute_root->obj);
    if(s->pipeline)addref(&s->pipeline->obj);
    if(s->target)addref(&s->target->obj);
    if(s->uav)addref(&s->uav->obj);
    retain_args(&s->args);
    for(unsigned i=0;i<s->dispatch_count;i++){
        ComputeDispatch *c=&s->dispatches[i];
        addref(&c->pipeline->obj);
        if(c->uav)addref(&c->uav->obj);
        retain_args(&c->args);
    }
    return s;
}
static void deferred_destroy(DeferredOp *op){
    if(op->fence)release(&op->fence->obj);
    for(unsigned i=0;i<op->count;i++){
        List *l=op->lists[i];
        InterlockedDecrement(&l->allocator->deferred);
        release(&l->obj);
    }
    free(op);
}
/* Every active FIFO holds its queue alive, including when the application
 * releases its own queue reference before an awaited signal arrives. */
static void deferred_append(Queue *q,DeferredOp *op){
    Device *d=q->obj.parent;
    if(!q->head){
        addref(&q->obj);
        q->blocked_next=d->blocked_queues;d->blocked_queues=q;
        q->head=op;
    }else q->tail->next=op;
    q->tail=op;++d->deferred_count;
}
/* Lock held. Process at most one head per queue per pass; repeat on
 * progress to resolve chains. No fabricated completion or future wait RPC.
 * A known native ticket can block until real GPU completion. */
static HRESULT scheduler_drain(Device *d){
    int progress;
    do{
        progress=0;
        Queue **link=&d->blocked_queues;
        while(*link){
            Queue *q=*link;DeferredOp *op=q->head;
            HRESULT hr=S_OK;
            if(op->kind==DEFER_WAIT){
                uint64_t ticket=0;
                hr=wh_fence_prepare_wait(&op->fence->backing,fence_poll_ticket,d,op->value,&ticket);
                if(hr==E_NOTIMPL){link=&q->blocked_next;continue;}
                if(SUCCEEDED(hr))hr=wh_fence_finish_wait(&op->fence->backing,fence_wait_ticket,d,ticket);
            }else if(op->kind==DEFER_SIGNAL){
                hr=wh_fence_signal(&op->fence->backing,fence_poll_ticket,d,q->ticket,op->value);
            }else{
                execute_now(q,op->count,op->lists);
                if(q->ticket)hr=fence_wait_ticket(d,q->ticket);
            }
            /* Failure of previously accepted work has no HRESULT return
             * channel to its caller. Do not lose or falsely retire it. */
            if(FAILED(hr))fatal("native deferred queue operation failed");
            q->head=op->next;
            --d->deferred_count;
            if(!q->head){
                q->tail=NULL;*link=q->blocked_next;q->blocked_next=NULL;
                deferred_destroy(op);
                release(&q->obj);
            }else{
                deferred_destroy(op);link=&q->blocked_next;
            }
            progress=1;
        }
    }while(progress);
    return S_OK;
}
static HRESULT enqueue_fence(Queue *q,Fence *f,uint64_t n,unsigned kind){
    if(q->obj.parent->deferred_count>=WH_DEFERRED_LIMIT)return E_OUTOFMEMORY;
    DeferredOp *op=calloc(1,sizeof(*op));if(!op)return E_OUTOFMEMORY;
    op->kind=kind;op->fence=f;op->value=n;
    addref(&f->obj);deferred_append(q,op);
    return S_OK;
}
static HRESULT WINAPI queue_signal(Queue *q,Fence *f,uint64_t n){
    if(!child(f?&f->obj:NULL,q->obj.parent,FENCE))return E_INVALIDARG;
    Device *d=q->obj.parent;
    AcquireSRWLockExclusive(&scheduler_lock);
    HRESULT hr=q->head?enqueue_fence(q,f,n,DEFER_SIGNAL):
        wh_fence_signal(&f->backing,fence_poll_ticket,d,q->ticket,n);
    if(SUCCEEDED(hr))hr=scheduler_drain(d);
    ReleaseSRWLockExclusive(&scheduler_lock);
    return hr;
}
static HRESULT WINAPI queue_wait(Queue *q,Fence *f,uint64_t n){
    if(!child(f?&f->obj:NULL,q->obj.parent,FENCE))return E_INVALIDARG;
    Device *d=q->obj.parent;
    AcquireSRWLockExclusive(&scheduler_lock);
    HRESULT hr=enqueue_fence(q,f,n,DEFER_WAIT);
    if(SUCCEEDED(hr))hr=scheduler_drain(d);
    ReleaseSRWLockExclusive(&scheduler_lock);
    return hr;
}
static void WINAPI execute(Queue *q,UINT count,List *const *lists){
    if(!count)return;
    Device *d=q->obj.parent;
    AcquireSRWLockExclusive(&scheduler_lock);
    if(!q->head)execute_now(q,count,lists);
    else{
        if(count>64||!lists||d->deferred_count>=WH_DEFERRED_LIMIT)fatal("deferred submission capacity");
        DeferredOp *op=calloc(1,sizeof(*op)+(size_t)count*sizeof(List *));
        if(!op)fatal("deferred submission allocation");
        op->kind=DEFER_EXECUTE;
        for(UINT i=0;i<count;i++){
            List *l=lists[i];
            if(!child(l?&l->obj:NULL,d,LIST)||l->phase!=CLOSED||FAILED(l->error)||
                l->generation!=l->allocator->generation||l->allocator->type!=q->type)
                fatal("invalid deferred command list");
            /* XMem backing can be invalidated independently of COM refs. */
            for(unsigned j=0;j<l->count;j++)
                if(l->copies[j].src->backing||l->copies[j].dst->backing)
                    fatal("deferred XMem copy unsupported");
            List *s=snapshot_list(l);
            if(!s){deferred_destroy(op);fatal("deferred command snapshot allocation");}
            op->lists[op->count++]=s;
        }
        deferred_append(q,op);
    }
    if(FAILED(scheduler_drain(d)))fatal("native scheduler drain failed");
    ReleaseSRWLockExclusive(&scheduler_lock);
}
static void WINAPI update_tiles(Queue *q,Resource *r,UINT regions,const D3D12_TILED_RESOURCE_COORDINATE *coord,const D3D12_TILE_REGION_SIZE *size,MemoryHeap *h,UINT ranges,const D3D12_TILE_RANGE_FLAGS *range_flags,const UINT *offsets,const UINT *counts,D3D12_TILE_MAPPING_FLAGS flags){
    AcquireSRWLockExclusive(&scheduler_lock);
    if(q->head)fatal("tile update behind unresolved queue wait unsupported");
    update_tiles_now(q,r,regions,coord,size,h,ranges,range_flags,offsets,counts,flags);
    ReleaseSRWLockExclusive(&scheduler_lock);
}
typedef struct { uint64_t token; uint32_t resource_count,padding; Resource *const *resources; } PresentPlane;
static HRESULT present_now(Queue *q,UINT count,const PresentPlane *planes,const void *params){
    if(q->type!=D3D12_COMMAND_LIST_TYPE_DIRECT||count!=1||!planes||params||planes->resource_count!=1||!planes->resources)return E_NOTIMPL;
    Resource *r=planes->resources[0];
    if(!child(r?&r->obj:NULL,q->obj.parent,RES)||r->desc.Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE2D||r->desc.Format!=DXGI_FORMAT_R8G8B8A8_UNORM||r->state!=D3D12_RESOURCE_STATE_COPY_SOURCE)return E_INVALIDARG;
    uint8_t b[16];wh_put64(b,r->id);wh_put64(b+8,planes->token);
    return status(wh_rpc_call(&q->obj.parent->rpc,34,b,16,NULL,0));
}
static HRESULT WINAPI present_x(Queue *q,UINT count,const PresentPlane *planes,const void *params){
    AcquireSRWLockExclusive(&scheduler_lock);
    HRESULT hr=q->head?E_NOTIMPL:present_now(q,count,planes,params);
    ReleaseSRWLockExclusive(&scheduler_lock);
    return hr;
}
#define SLOT(table,i,fn) (table)[i]=(Slot)(fn)
static void common(Slot *t,unsigned n,int child_object){
    if(n>sizeof(unsupported_slots)/sizeof(unsupported_slots[0]))fatal("vtable diagnostic capacity");
    for(unsigned i=0;i<n;i++)t[i]=unsupported_slots[i];
    SLOT(t,0,query);SLOT(t,1,addref);SLOT(t,2,release);SLOT(t,3,get_private);SLOT(t,4,set_private);
    SLOT(t,5,set_interface);SLOT(t,6,set_name);if(child_object)SLOT(t,7,get_device);
}
static BOOL CALLBACK init_tables(PINIT_ONCE once,PVOID param,PVOID *context){
    (void)once;(void)param;(void)context;
    common(dev_vt,160,0);common(res_vt,32,1);common(alloc_vt,16,1);common(list_vt,149,1);common(queue_vt,64,1);common(fence_vt,16,1);common(heap_vt,16,1);common(root_vt,8,1);common(pipeline_vt,14,1);common(memory_heap_vt,11,1);
    SLOT(dev_vt,8,create_queue);SLOT(dev_vt,9,create_allocator);SLOT(dev_vt,27,create_resource);SLOT(dev_vt,36,create_fence);SLOT(dev_vt,73,create_list);SLOT(dev_vt,14,create_heap);SLOT(dev_vt,15,increment_size);SLOT(dev_vt,17,create_cbv);SLOT(dev_vt,18,create_srv);SLOT(dev_vt,19,create_uav);SLOT(dev_vt,20,create_rtv);SLOT(dev_vt,22,create_sampler);SLOT(dev_vt,23,copy_descriptors);SLOT(dev_vt,24,copy_descriptors_simple);SLOT(dev_vt,16,create_root);SLOT(dev_vt,60,create_graphics_pipeline);SLOT(dev_vt,62,create_compute_pipeline);SLOT(dev_vt,67,deserialize_compute);SLOT(dev_vt,25,allocation_info);SLOT(dev_vt,28,create_memory_heap);SLOT(dev_vt,29,create_placed);SLOT(dev_vt,30,create_reserved);SLOT(dev_vt,34,make_resident);SLOT(dev_vt,35,evict);SLOT(dev_vt,42,resource_tiling);SLOT(dev_vt,44,create_virtual);SLOT(dev_vt,74,register_pages);SLOT(dev_vt,75,unregister_pages);SLOT(memory_heap_vt,8,memory_heap_desc);
    SLOT(heap_vt,8,heap_desc);SLOT(heap_vt,9,cpu_handle);SLOT(heap_vt,10,gpu_handle);
    SLOT(res_vt,8,map);SLOT(res_vt,9,unmap);SLOT(res_vt,10,resource_desc);SLOT(res_vt,11,gpu_address);SLOT(res_vt,14,heap_props);
    SLOT(alloc_vt,8,reset_allocator);SLOT(list_vt,8,list_type);SLOT(list_vt,9,close_list);SLOT(list_vt,10,reset_list);SLOT(list_vt,15,copy_buffer);SLOT(list_vt,16,copy_texture);SLOT(list_vt,26,transition);SLOT(list_vt,52,clear_rtv);SLOT(list_vt,12,draw);SLOT(list_vt,14,dispatch_compute);SLOT(list_vt,32,bind_descriptor_heaps);SLOT(list_vt,35,bind_compute_table);SLOT(list_vt,36,unimplemented_table);SLOT(list_vt,33,bind_compute_root);SLOT(list_vt,37,compute_constant);SLOT(list_vt,39,compute_constants);SLOT(list_vt,41,bind_cbv);SLOT(list_vt,43,bind_srv);SLOT(list_vt,45,bind_uav);SLOT(list_vt,20,topology);SLOT(list_vt,21,viewport);SLOT(list_vt,22,scissors);SLOT(list_vt,25,bind_pipeline);SLOT(list_vt,34,bind_root);SLOT(list_vt,40,constants);SLOT(list_vt,50,targets);
    SLOT(queue_vt,8,update_tiles);SLOT(queue_vt,10,execute);SLOT(queue_vt,14,queue_signal);SLOT(queue_vt,15,queue_wait);SLOT(queue_vt,30,present_x);
    SLOT(fence_vt,8,completed);SLOT(fence_vt,9,on_completion);SLOT(fence_vt,10,signal_fence);
    return TRUE;
}
static int supported_profile(const uint32_t *params){
    /* Exact reviewed default parameter records; extended retail options excluded. */
    static const uint32_t p2[16]={0x20002,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};
    static const uint32_t p4[18]={0x20004,0,UINT32_MAX,0,0,0,UINT32_MAX,UINT32_MAX};
    if(!params)return 0;
    if(params[0]==0x20002)return memcmp(params,p2,sizeof(p2))==0;
    if(params[0]==0x20004){uint32_t v[18];memcpy(v,params,sizeof(v));if(v[9]>1)return 0;v[9]=0;return memcmp(v,p4,sizeof(v))==0;}
    return 0;
}
static int capacity_number(const char *name,uint32_t *out){
    const char *s=getenv(name);
    if(!s||!*s||strlen(s)>4||(s[0]=='0'&&s[1]))return 0;
    uint32_t n=0;
    for(;*s;s++){if(*s<'0'||*s>'9')return 0;n=n*10+(unsigned)(*s-'0');}
    *out=n;return 1;
}
static int mvp_capacity_ok(void){
    const char *opt=getenv("WORMHOLE_NATIVE_MVP_CAPACITY");
    const char *logical=getenv("WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB"),*arena=getenv("WORMHOLE_NATIVE_GPU_ARENA_MIB");
    const char *physical=getenv("WORMHOLE_NATIVE_PHYSICAL_BUDGET_MIB"),*reserve=getenv("WORMHOLE_NATIVE_LIVE_BUDGET_RESERVE_MIB");
    if(!opt)return logical&&!strcmp(logical,"128")&&arena&&!strcmp(arena,"32")&&!physical&&!reserve;
    if(strcmp(opt,"1"))return 0;
    uint32_t l,a,p,r;
    if(!capacity_number("WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB",&l)||
       !capacity_number("WORMHOLE_NATIVE_GPU_ARENA_MIB",&a)||
       !capacity_number("WORMHOLE_NATIVE_PHYSICAL_BUDGET_MIB",&p)||
       l<128||l>8192||a<32||a>4095||p>l||a+64>p)return 0;
    const char *cpu=getenv("WORMHOLE_REQUIRE_CPU");
    if(cpu&&!strcmp(cpu,"1"))return !reserve;
    return capacity_number("WORMHOLE_NATIVE_LIVE_BUDGET_RESERVE_MIB",&r)&&r>=64&&r<=1024;
}
static int mvp_profile_ok(void){
    const char *mvp=getenv("WORMHOLE_NATIVE_MVP");if(!mvp)return 1;
    if(strcmp(mvp,"1")||!mvp_capacity_ok())return 0;
    const char *dynamic=getenv("WORMHOLE_NATIVE_DYNAMIC_PRESENT");if(dynamic&&strcmp(dynamic,"1"))return 0;
    static const char *const required[][2]={
        {"WORMHOLE_NATIVE_GRAPHICS","1"},{"WORMHOLE_NATIVE_COMPUTE","1"},
        {"WORMHOLE_NATIVE_PRESENT","1"},{"WORMHOLE_NATIVE_INLINE_ROOTS","1"},
        {"WORMHOLE_NATIVE_DESCRIPTOR_HEAPS","1"},{"WORMHOLE_NATIVE_BUFFER_TABLES","1"},
        {"WORMHOLE_NATIVE_TEXTURE_HEAPS","1"}
    };
    static const char *const incompatible[]={
        "WORMHOLE_NATIVE_SPARSE_BUFFERS","WORMHOLE_NATIVE_XBOX_SPARSE","WORMHOLE_NATIVE_RESIDENCY",
        "WORMHOLE_NATIVE_ASYNC_COPY","WORMHOLE_NATIVE_ASYNC_COMPUTE",
        "WORMHOLE_NATIVE_XDAT_HELPER"
    };
    for(size_t i=0;i<sizeof(required)/sizeof(required[0]);i++){
        const char *value=getenv(required[i][0]);
        if(!value||strcmp(value,required[i][1])){fprintf(stderr,"MVP missing or invalid %s\n",required[i][0]);return 0;}
    }
    const char *xmem=getenv("WORMHOLE_NATIVE_MVP_XMEM");
    if(xmem&&strcmp(xmem,"1"))return 0;
    const char *access=getenv("WORMHOLE_NATIVE_XMEM_ACCESS"),*writeback=getenv("WORMHOLE_NATIVE_XMEM_WRITEBACK");
    if(xmem?(!access||strcmp(access,"1")||!writeback||strcmp(writeback,"1")):(access||writeback))return 0;
    for(size_t i=0;i<sizeof(incompatible)/sizeof(incompatible[0]);i++){
        if(getenv(incompatible[i])){fprintf(stderr,"MVP incompatible %s\n",incompatible[i]);return 0;}
    }
    return 1;
}
__declspec(dllexport) HRESULT WINAPI D3D12XboxCreateDevice(void *adapter,const void *params,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12Device,out);if(FAILED(hr))return hr;
    if(!params)return E_INVALIDARG;
    if(adapter||!supported_profile(params)||!mvp_profile_ok())return E_NOTIMPL;
    if(!InitOnceExecuteOnce(&tables_once,init_tables,NULL,NULL))return E_FAIL;
    Device *d=calloc(1,sizeof(*d));if(!d)return E_OUTOFMEMORY;
    if(!wh_rpc_connect(&d->rpc)){free(d);return E_FAIL;}
    uint8_t features[4]={0};const char *graphics=getenv("WORMHOLE_NATIVE_GRAPHICS");if(graphics&&strcmp(graphics,"1")==0)features[0]=2;const char *compute=getenv("WORMHOLE_NATIVE_COMPUTE");d->compute_enabled=compute&&strcmp(compute,"1")==0;if(d->compute_enabled)features[0]|=16;const char *inline_roots=getenv("WORMHOLE_NATIVE_INLINE_ROOTS");d->inline_roots=d->compute_enabled&&inline_roots&&strcmp(inline_roots,"1")==0;d->next_va=UINT64_C(0x100000000);const char *sparse=getenv("WORMHOLE_NATIVE_XBOX_SPARSE");d->sparse_guest=sparse&&strcmp(sparse,"1")==0;const char *residency=getenv("WORMHOLE_NATIVE_RESIDENCY");d->residency_enabled=!d->compute_enabled&&residency&&strcmp(residency,"1")==0;const char *textures=getenv("WORMHOLE_NATIVE_TEXTURE_HEAPS");d->texture_heaps=textures&&strcmp(textures,"1")==0;hr=status(wh_rpc_call(&d->rpc,1,features,4,NULL,0));
    if(FAILED(hr)){wh_rpc_disconnect(&d->rpc);free(d);return hr;}
    init_obj(&d->obj,dev_vt,DEV,NULL);d->next_descriptor=0x10000;const char *descriptor_heaps=getenv("WORMHOLE_NATIVE_DESCRIPTOR_HEAPS");d->descriptor_heaps=descriptor_heaps&&strcmp(descriptor_heaps,"1")==0;const char *tables=getenv("WORMHOLE_NATIVE_BUFFER_TABLES");d->buffer_tables=d->descriptor_heaps&&d->inline_roots&&tables&&strcmp(tables,"1")==0;const char *async=getenv("WORMHOLE_NATIVE_ASYNC_COPY");d->async_copy=async&&strcmp(async,"1")==0;const char *async_compute=getenv("WORMHOLE_NATIVE_ASYNC_COMPUTE");d->async_compute=d->compute_enabled&&async_compute&&strcmp(async_compute,"1")==0;const char *writeback=getenv("WORMHOLE_NATIVE_XMEM_WRITEBACK");d->xmem_writeback=writeback&&strcmp(writeback,"1")==0;const char *access=getenv("WORMHOLE_NATIVE_XMEM_ACCESS");d->xmem_access=access&&strcmp(access,"1")==0;vm_device_created();*out=d;return S_OK;
}
/* Explicit CPU-only serialization service. The reference export delegates
 * to this same standard ABI. Never create a desktop device or use a
 * desktop graphics execution fallback. Keep the module reference alive
 * for returned ID3DBlob objects. Only the ordinal-qualified build exports
 * this adapter; older fixture links remain unchanged. */
typedef HRESULT (WINAPI *SerializeRoot)(const D3D12_VERSIONED_ROOT_SIGNATURE_DESC *,ID3DBlob **,ID3DBlob **);
static INIT_ONCE serializer_once=INIT_ONCE_STATIC_INIT;
static SerializeRoot serialize_root;
static BOOL CALLBACK init_serializer(PINIT_ONCE once,PVOID param,PVOID *context){
    (void)once;(void)param;(void)context;
    HMODULE module=LoadLibraryExW(L"d3d12.dll",NULL,LOAD_LIBRARY_SEARCH_SYSTEM32);
    if(module){
        serialize_root=(SerializeRoot)(Slot)GetProcAddress(module,"D3D12SerializeVersionedRootSignature");
        if(!serialize_root)FreeLibrary(module);
    }
    return TRUE;
}
HRESULT WINAPI wh_serialize_versioned_root_signature(const D3D12_VERSIONED_ROOT_SIGNATURE_DESC *desc,ID3DBlob **blob,ID3DBlob **error){
    if(blob)*blob=NULL;
    if(error)*error=NULL;
    if(!blob)return E_POINTER;
    if(!desc||blob==error)return E_INVALIDARG;
    if(!InitOnceExecuteOnce(&serializer_once,init_serializer,NULL,NULL)||!serialize_root){
        fprintf(stderr,"WORMHOLE_NATIVE_UNSUPPORTED root_signature_serializer_unavailable\n");
        fflush(stderr);
        return HRESULT_FROM_WIN32(ERROR_PROC_NOT_FOUND);
    }
    return serialize_root(desc,blob,error);
}
__declspec(dllexport) HRESULT WINAPI D3D12XboxSetProcessDebugFlags(uint32_t flags){
    InterlockedExchange(&debug_flags,(LONG)(flags&0x83f00001u));return S_OK;
}
__declspec(dllexport) uint32_t WINAPI D3D12XboxGetProcessDebugFlags(void){
    return (uint32_t)InterlockedCompareExchange(&debug_flags,0,0);
}
