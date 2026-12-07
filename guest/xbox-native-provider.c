/* SPDX-License-Identifier: GPL-3.0-only */
/* Experimental Xbox base-interface transfer subset, independently implemented.
 * Slot/signature facts reviewed against pinned TuxBox; see V06D document.
 * No desktop D3D12 device or graphics execution path is used.
 */
#include "rpc-client.h"
#include "va-index.h"
#include "xmem-backing.h"
#include "virtual-dword-lease.h"
#include "fence-state.h"
#include "frame-clock.h"
#include "clock-calibration.h"
#include "timestamp-writeback.h"
#include "cpu-clzero.h"
#include "allocator-callback.h"
#include "ordered-async-policy.h"
#include "depth-attachment-policy.h"
#include "native-resource-policy.h"
#include "native-copy-footprint.h"
#include "native-sampler-filter.h"
#include "native-feature-query.h"
#include "native-input-wire.h"
#include "sparse-texture-layout.h"
#include "graphics-record-wire.h"
#include "graphics-pair-pool.h"
#include "structured-buffer-record.h"
#include "page-mapping-policy.h"
#include <initguid.h>
#include <d3d12.h>
#include "retail-layout-abi.h"
#include <stdlib.h>
#include <string.h>
#include <stdio.h>
#include <math.h>
#include <limits.h>
typedef void (WINAPI *Slot)(void);
typedef struct Device Device;
typedef struct Heap Heap;
typedef struct Resource Resource;
typedef struct MemoryHeap MemoryHeap;
typedef struct Queue Queue;
typedef struct DeferredOp DeferredOp;
typedef struct { Slot *vt; volatile LONG refs; unsigned kind; Device *parent; } Obj;
enum {DEV,RES,ALLOC,LIST,QUEUE,FENCE,HEAP,ROOT,PIPELINE,MEMHEAP,QUERYHEAP,COMMANDSIGNATURE};
typedef struct {Obj obj;uint64_t id;D3D12_QUERY_HEAP_DESC desc;} NativeQueryHeap;
static Slot native_query_vt[8];
typedef struct {Obj obj;UINT stride,guest_kind,native_kind,node;Obj *root;} NativeCommandSignature;
static Slot native_command_signature_vt[8];
enum {FRESH,OPEN,CLOSED};
typedef void (WINAPI *Invalidate)(uint64_t,uint64_t);
typedef void (WINAPI *SetInvalidation)(Invalidate);
typedef struct { uint64_t base,bytes,token; } PagePool;
struct Device { Obj obj; BYTE use_descriptor_api; WhRpc rpc; Heap *heaps; SRWLOCK heap_lock; uint64_t next_descriptor; uint32_t descriptor_count; int descriptor_heaps,buffer_tables,sparse_guest,sparse_textures,residency_enabled,texture_heaps; HMODULE xmem; SetInvalidation set_invalidation; PagePool pools[64]; uint64_t next_pool; int async_copy,async_compute,async_ordered,compute_enabled,xmem_writeback,xmem_access,inline_roots,input_assembly; WhVaIndex va_index; SRWLOCK addressed_lock; Resource *addressed_buffers,*addressed_attachments,*native_views,*dword_mirrors; unsigned dword_mirror_count; uint64_t next_va; WhFenceDomain fence_domain; Queue *blocked_queues; unsigned deferred_count; LONG closed_pool_lists[2]; WhFrameClock frames; };
_Static_assert(offsetof(Device,use_descriptor_api)==0x18,"Xbox descriptor API selector offset");
struct Resource { Obj obj; uint64_t id; D3D12_RESOURCE_DESC desc; D3D12_HEAP_PROPERTIES heap; D3D12_RESOURCE_STATES state; int placed,reserved,pageable,retail_addressed,xg_addressed,attachment_addressed,attachment_execution,dword_arena; uint64_t attachment_bytes,xg_bytes; Resource *addressed_next,*view_next,*dword_next; int view_registered; uint32_t residency; MemoryHeap *placed_pool; MemoryHeap **tile_refs; WhSparseTextureLayout *sparse_texture; uint8_t *mapped; WhBacking *backing; WhVirtualDwordLease virtual_dword; uint64_t guest_va,pool,va; WhMapping mapping; HMODULE display_module; void *display_memory; SIZE_T display_bytes; void (WINAPI *display_free)(void *,uint64_t); };
struct MemoryHeap { Obj obj; uint64_t id; D3D12_HEAP_DESC desc; int tile_pool,image_heap; uint64_t sparse_id; SRWLOCK materialize_lock; };
typedef struct { Obj obj; uint64_t generation; int recording; volatile LONG deferred; D3D12_COMMAND_LIST_TYPE type; WhAllocatorCallback command_memory; } Allocator;
struct Queue { Obj obj; D3D12_COMMAND_LIST_TYPE type; uint64_t ticket; DeferredOp *head,*tail; Queue *blocked_next; };
/* Serializes scheduler entry points. Native RPC already serializes the
 * host session; no lock is held while waiting for an unknown future signal. */
static SRWLOCK scheduler_lock=SRWLOCK_INIT;
/* Weak arena index: only command recordings own references. Serialize
 * creation with lookup; final Release unlinks before destroying backing. */
static SRWLOCK dword_mirror_lock=SRWLOCK_INIT;
#define WH_DWORD_MIRROR_LIMIT 128u
enum { VIEW_EMPTY, VIEW_CBV, VIEW_SRV, VIEW_UAV, VIEW_SAMPLER, VIEW_RTV, VIEW_DSV, VIEW_NATIVE_SRV, VIEW_NATIVE_UAV };
typedef struct {
    Resource *resource; unsigned kind;
    union { D3D12_CONSTANT_BUFFER_VIEW_DESC cbv; D3D12_SHADER_RESOURCE_VIEW_DESC srv;
        D3D12_UNORDERED_ACCESS_VIEW_DESC uav; D3D12_SAMPLER_DESC sampler; D3D12_DEPTH_STENCIL_VIEW_DESC dsv; uint32_t native_key[8]; } data;
} Descriptor;
typedef void *(WINAPI *DescriptorAllocate)(SIZE_T,uint64_t);
typedef void (WINAPI *DescriptorFree)(void *,uint64_t);
#define WH_DESCRIPTOR_ATTRIBUTES UINT64_C(0x04800004)
#define WH_DISPLAY_ATTRIBUTES UINT64_C(0x30808000)
struct Heap { Obj obj; Heap *next; D3D12_DESCRIPTOR_HEAP_DESC desc; uint64_t base; HMODULE arena_module; DescriptorFree free_arena; Descriptor slots[]; };
#define WH_DESCRIPTOR_STRIDE 32u
#define WH_DESCRIPTOR_MAX 65536u
#define WH_DESCRIPTOR_TOTAL 262144u
#define WH_DESCRIPTOR_GPU_TAG UINT64_C(0x1000000000000000)
typedef struct { Obj obj; size_t len; int compute,inline_abi,metadata_only; uint32_t layout[32]; uint8_t bytes[]; } Root;
typedef struct { Obj obj; uint64_t id; Root *root; int compute; DXGI_FORMAT format,depth_format; int retail_raster,retail_compute,depth_active,normalized_profile; UINT extra_count,samples; DXGI_FORMAT extra_formats[7]; WhInputLayout *input; UINT table_count; uint32_t (*table_plan)[4];
    /* Private observation PSOs own the exact original pair but have no
       host executable pipeline ID. They may never enter the draw RPC. */
    const uint8_t *raw_pair; size_t raw_vs_bytes,raw_ps_bytes; WhRawPair *raw_owner;
    uint8_t *raw_profile;size_t raw_profile_bytes;
} Pipeline;
static SRWLOCK raw_pair_lock=SRWLOCK_INIT;
static WhRawPairPool raw_pair_pool;
#define WH_RAW_PAIR_BUDGET (32u*1024u*1024u)
typedef struct { Resource *views[32]; uint64_t offsets[32];
    /* Root constants are distinct from the fixture's four DWORDs. Values
       are copied with ImageOp.graphics and reset with the root identity. */
    uint32_t values[64]; uint64_t initialized;
} GraphicsArgs;
typedef struct { Resource *resource; uint64_t offset,bytes; UINT stride; } InputBinding;
typedef struct { InputBinding vertices[32],index; UINT index_format; } InputState;
typedef struct { Resource *resource; uint64_t offset,bytes; UINT parameter,descriptor,kind,stages; uint64_t sampler; } GraphicsTableRow;
typedef struct { volatile LONG refs; Device *device; uint64_t variant; WhInputDraw draw; InputState bindings; Resource *depth; UINT topology,stencil_ref,extra_count; Resource *extra[7]; D3D12_VIEWPORT viewport; RECT scissor; UINT table_count,static_table_count; GraphicsTableRow *table;
    /* Volatile descriptors retain the bound heap/handle, not its contents.
       Rows are acquired per actual execution, including after a queue wait. */
    Heap *table_heaps[2]; uint64_t table_handles[32];
    Resource *indirect_args,*indirect_count; uint64_t argument_offset,count_offset; UINT max_count,stride;
} InputSnapshot;
#define WH_INPUT_IMAGE_OP UINT64_C(4096)
#define WH_DEPTH_CLEAR_OP UINT64_C(4097)
#define WH_SPARSE_TEXTURE_COPY_OP UINT64_C(4098)
#define WH_SPARSE_IMAGE_COPY_OP UINT64_C(4099)
typedef struct { Resource *image,*buffer; Pipeline *pipeline; uint64_t words[6]; D3D12_RESOURCE_STATES before,after; GraphicsArgs graphics; InputSnapshot *input; } ImageOp;
typedef struct { Resource *src,*dst; uint64_t so,doff,n; } Copy;
typedef struct { NativeQueryHeap *heap; Resource *dst; uint64_t offset; UINT first,count; int direct_address; } TimestampOp;
#define WH_TIMESTAMP_OPS 63u
typedef struct { uint32_t values[32],mask; Resource *views[32]; uint64_t offsets[32],table_handle; Resource *table_backing;
    /* Independent metadata-only root constants; never overlay table SGPRs. */
    uint32_t retail_values[64]; uint64_t retail_mask;
} RootArgs;
typedef struct { volatile LONG refs; Device *device; uint64_t id; uint32_t read_mask,write_mask,uniform_mask; Resource *images[32]; UINT groups[3]; Resource *indirect_args,*indirect_count; uint64_t argument_offset,count_offset; UINT max_count,stride; } TypedDispatch;
typedef struct { Pipeline *pipeline; Resource *uav; uint64_t offset; RootArgs args; TypedDispatch *typed; } ComputeDispatch;
/* Device11 code reads packet bounds inline and may write pipeline words.
 * Empty bounds route commands through the vtable. Keep guest writes away
 * from the allocator and the provider's recorded operations. */
typedef struct { Obj obj; uintptr_t write_cursor,reserved1[2],packet_end;
    uint8_t reserved2[0x540-0x38],pipeline_packets[32];
    unsigned barrier_count; int pool_list;
    Allocator *allocator; uint64_t generation; int phase; HRESULT error; unsigned count; Copy copies[64]; unsigned image_count; ImageOp images[64]; Root *root,*compute_root; Heap *bound_heaps[2]; Pipeline *pipeline; Resource *target; GraphicsArgs graphics; D3D12_VIEWPORT viewport; RECT scissor; UINT topology,mask; uint32_t constants[4]; int has_viewport,has_scissor; Resource *uav; uint64_t uav_offset; RootArgs args; unsigned dispatch_count,dispatch_capacity; ComputeDispatch *dispatches; unsigned ordered_count; uint8_t ordered[192]; unsigned timestamp_count; TimestampOp timestamps[WH_TIMESTAMP_OPS]; NativeQueryHeap *timestamp_page; UINT timestamp_next;
    /* One ordered, leased CPU counter wait per list in the initial transfer profile. */
    Resource *wait64_resource; uint64_t wait64_offset,wait64_reference; unsigned wait64_position;
    InputState input; Resource *depth_target; UINT stencil_ref,extra_count; Resource *extra_targets[7]; uint64_t graphics_tables[32];
} List;
_Static_assert(offsetof(List,write_cursor)==0x18 && offsetof(List,packet_end)==0x30 &&
               offsetof(List,pipeline_packets)==0x540,"retail command list packet layout");
enum { ORDER_GLOBAL_BARRIER=192, ORDER_TIMESTAMP_FIRST=193, WIRE_GLOBAL_BARRIER=60, WIRE_TIMESTAMP_WRITE=83, WIRE_TIMESTAMP_RESOLVE=84, WIRE_DWORD_WRITE=87 };
typedef struct { Obj obj; WhFence backing; } Fence;
static Slot dev_vt[160],res_vt[32],alloc_vt[16],list_vt[149],queue_vt[64],fence_vt[16],heap_vt[16],root_vt[8],pipeline_vt[14],memory_heap_vt[11];
/* The Xbox Device11 startup ABI dispatches different queue methods and
 * permits the guest to read the queue type directly at offset 0x10. */
static const GUID xbox_device11 = {0x5405c344,0xd457,0x444e,{0xb4,0xdd,0x23,0x66,0xe4,0x5a,0xee,0x39}};
static const GUID xbox_list6={0xc3827890,0x4024,0x474c,{0x98,0xcf,0x64,0x5b,0x51,0xdc,0x48,0x74}};
static Slot retail_device_vt[160], retail_queue_vt[64], retail_list6_vt[149];
typedef struct { Slot *vt; Queue *core; D3D12_COMMAND_LIST_TYPE type; LONG refs; } RetailQueue;
_Static_assert(offsetof(RetailQueue,type)==0x10,"Xbox queue type offset");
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
/* Serialize first-use subscription across command-list recorders and page
 * registration. The callback topology lock is never held across XMem calls. */
static SRWLOCK xmem_setup_lock=SRWLOCK_INIT;
static HRESULT ensure_xmem_subscription(Device *d){
    HRESULT hr=S_OK;AcquireSRWLockExclusive(&xmem_setup_lock);
    if(!d->xmem){
        if(!GetModuleHandleExW(0,L"xmem.dll",&d->xmem))hr=E_NOTIMPL;
        else{
            d->set_invalidation=(SetInvalidation)(Slot)GetProcAddress(d->xmem,"TuxBoxSetBackingInvalidationCallback");
            if(!d->set_invalidation){FreeLibrary(d->xmem);d->xmem=NULL;hr=E_NOTIMPL;}
            else subscribe_backing(d);
        }
    }
    ReleaseSRWLockExclusive(&xmem_setup_lock);return hr;
}
static int pool_live(Device *d,uint64_t token){
    for(unsigned i=0;i<64;i++)if(d->pools[i].token==token)return 1;
    return 0;
}
static int backing_live(Resource *r){
    return r->retail_addressed||!r->backing||(wh_mapping_live(&r->mapping)&&(r->dword_arena&&!r->pool?1:pool_live(r->obj.parent,r->pool)));
}
static int equal(const GUID *a,const GUID *b){return a&&b&&memcmp(a,b,sizeof(*a))==0;}
static volatile LONG wh_xdxr_trace_active,wh_xdxr_trace_count;
static HRESULT wh_xdxr_trace_hr(const char *method,unsigned line,HRESULT hr){
    if(InterlockedCompareExchange(&wh_xdxr_trace_active,0,0)&&
       InterlockedIncrement(&wh_xdxr_trace_count)<=256){
        fprintf(stderr,"V07 POST_ROOT_API method=%s line=%u hr=%08lx\n",method,line,(unsigned long)(uint32_t)hr);
        fflush(stderr);
    }
    return hr;
}
static void fatal(const char *msg){
    fprintf(stderr,"Wormhole native experimental ABI: %s\n",msg);fflush(stderr);
    TerminateProcess(GetCurrentProcess(),0xe001);abort();
}
/* Unknown signatures can include hidden structure-return arguments.
 * Do not assume the first argument is a valid object or print raw pointers.
 * Report only a checked interface identity and image-relative caller. */
static void report_missing_caller(const char *name,unsigned slot,const void *caller){
    MEMORY_BASIC_INFORMATION region;
    if(VirtualQuery(caller,&region,sizeof(region))==sizeof(region)&&region.Type==MEM_IMAGE&&
       region.AllocationBase==GetModuleHandleW(NULL)&&(uintptr_t)caller>=(uintptr_t)region.AllocationBase)
        fprintf(stderr,"WORMHOLE_NATIVE_RETAIL_CALLER interface=%s slot=%u return_rva=%llx\n",
            name,slot,(unsigned long long)((uintptr_t)caller-(uintptr_t)region.AllocationBase));
}
static void unsupported_at(const Obj *o,unsigned slot,const void *caller){
    static const char *const names[]={"Device","Resource","Allocator","GraphicsCommandList","Queue","Fence","DescriptorHeap","RootSignature","PipelineState","Heap","QueryHeap","CommandSignature"};
    static Slot *const tables[]={dev_vt,res_vt,alloc_vt,list_vt,queue_vt,fence_vt,heap_vt,root_vt,pipeline_vt,memory_heap_vt,native_query_vt,native_command_signature_vt};
    Obj value={0};SIZE_T got=0;
    const char *name="unknown";
    if(o&&ReadProcessMemory(GetCurrentProcess(),o,&value,sizeof(value),&got)&&got==sizeof(value)&&
       value.kind<sizeof(names)/sizeof(names[0])&&
       (value.vt==tables[value.kind]||(value.kind==LIST&&value.vt==retail_list6_vt)||
        (value.kind==DEV&&value.vt==retail_device_vt)))
        name=names[value.kind];
    report_missing_caller(name,slot,caller);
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
#define WH_STUB(n) static void WINAPI unsupported_##n(Obj *o){unsupported_at(o,n,__builtin_return_address(0));}
WH_SLOTS(WH_STUB)
#undef WH_STUB
#define WH_ENTRY(n) (Slot)unsupported_##n,
static const Slot unsupported_slots[]={WH_SLOTS(WH_ENTRY)};
#undef WH_ENTRY
/* Unmapped structure-return methods can receive the caller's result pointer
 * first. Never inspect that pointer to identify the object in a diagnostic. */
static void retail_missing(const char *interface_name,unsigned slot,const void *caller){
    report_missing_caller(interface_name,slot,caller);
    fprintf(stderr,"WORMHOLE_NATIVE_UNSUPPORTED interface=%s slot=%u\n",interface_name,slot);
    fatal("unsupported retail Xbox ABI method");
}
#define RETAIL_STUB(n) \
    static void WINAPI retail_dev_##n(void){retail_missing("XboxDevice11",n,__builtin_return_address(0));} \
    static void WINAPI retail_queue_##n(void){retail_missing("XboxDevice11Queue",n,__builtin_return_address(0));}
WH_SLOTS(RETAIL_STUB)
#undef RETAIL_STUB
#define DEVICE_ENTRY(n) (Slot)retail_dev_##n,
#define QUEUE_ENTRY(n) (Slot)retail_queue_##n,
static const Slot retail_device_missing[]={WH_SLOTS(DEVICE_ENTRY)};
static const Slot retail_queue_missing[]={WH_SLOTS(QUEUE_ENTRY)};
#undef DEVICE_ENTRY
#undef QUEUE_ENTRY
#undef WH_SLOTS
static HRESULT status(int32_t s){return s==0?S_OK:s==-1?E_INVALIDARG:s==-2?E_OUTOFMEMORY:s==-5?E_NOTIMPL:E_FAIL;}
static ULONG WINAPI addref(Obj *o){LONG n=InterlockedIncrement(&o->refs);if(n<=1)fatal("invalid reference count");return (ULONG)n;}
static int image_dimension(D3D12_RESOURCE_DIMENSION dimension){
    return dimension==D3D12_RESOURCE_DIMENSION_TEXTURE1D||dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D||dimension==D3D12_RESOURCE_DIMENSION_TEXTURE3D;
}
static ULONG WINAPI release(Obj *o);
static int sparse_texture_rpc(Device *d,UINT cmd,uint64_t id){
    uint8_t b[16];wh_put32(b,1);wh_put32(b+4,cmd);wh_put64(b+8,id);
    return wh_rpc_call(&d->rpc,129,b,sizeof(b),NULL,0);
}
/* Native view owners are borrowed registry entries; retain under the same
 * lock used by final Release. No registry ref/cycle or recycled host ID. */
static HRESULT register_native_view_owner(Device *d,Resource *r){
    if(r->backing||r->xg_addressed||r->attachment_addressed||r->retail_addressed)return S_OK;
    AcquireSRWLockExclusive(&d->addressed_lock);
    if(!r->view_registered){r->view_next=d->native_views;d->native_views=r;r->view_registered=1;}
    ReleaseSRWLockExclusive(&d->addressed_lock);return S_OK;
}
static Resource *retain_native_view_owner(Device *d,uint64_t id){
    Resource *found=NULL;
    AcquireSRWLockShared(&d->addressed_lock);
    for(Resource *r=d->native_views;r;r=r->view_next)if(r->id==id){
        LONG refs=InterlockedCompareExchange(&r->obj.refs,0,0);
        while(refs>0&&refs<LONG_MAX){
            LONG old=InterlockedCompareExchange(&r->obj.refs,refs+1,refs);
            if(old==refs){found=r;break;}refs=old;
        }
        break;
    }
    ReleaseSRWLockShared(&d->addressed_lock);
    return found;
}
static void typed_retain(TypedDispatch *t){if(t&&InterlockedIncrement(&t->refs)<=1)fatal("invalid typed snapshot reference");}
static void typed_release(TypedDispatch *t){
    if(!t)return;
    LONG refs=InterlockedDecrement(&t->refs);
    if(refs<0)fatal("typed snapshot reference underflow");if(refs)return;
    /* Host descriptor sets/pins must retire before their guest images and
     * pipeline are released. Host release waits its actual last-use ticket. */
    if(t->id){uint8_t b[8];wh_put64(b,t->id);if(wh_rpc_call(&t->device->rpc,81,b,8,NULL,0))fatal("typed descriptor snapshot release failed");}
    for(unsigned i=0;i<32;i++)if(t->images[i])release(&t->images[i]->obj);
    if(t->indirect_args)release(&t->indirect_args->obj);
    if(t->indirect_count)release(&t->indirect_count->obj);
    free(t);
}
static void clear_args(RootArgs *a){for(unsigned i=0;i<32;i++)if(a->views[i])release(&a->views[i]->obj);if(a->table_backing)release(&a->table_backing->obj);memset(a,0,sizeof(*a));}
static void clear_graphics_args(GraphicsArgs *a){
    for(unsigned i=0;i<32;i++)if(a->views[i])release(&a->views[i]->obj);
    memset(a,0,sizeof(*a));
}
static void retain_graphics_args(GraphicsArgs *a){
    for(unsigned i=0;i<32;i++)if(a->views[i])addref(&a->views[i]->obj);
}
static void input_binding_clear(InputBinding *v){if(v->resource)release(&v->resource->obj);memset(v,0,sizeof(*v));}
static void input_state_clear(InputState *s){
    for(unsigned i=0;i<32;i++)input_binding_clear(&s->vertices[i]);
    input_binding_clear(&s->index);s->index_format=0;
}
static void input_state_retain(InputState *s){
    for(unsigned i=0;i<32;i++)if(s->vertices[i].resource)addref(&s->vertices[i].resource->obj);
    if(s->index.resource)addref(&s->index.resource->obj);
}
static void input_snapshot_retain(InputSnapshot *s){if(s&&InterlockedIncrement(&s->refs)<=1)fatal("invalid input snapshot reference");}
static void input_snapshot_release(InputSnapshot *s){
    if(!s)return;
    LONG refs=InterlockedDecrement(&s->refs);if(refs<0)fatal("input snapshot reference underflow");if(refs)return;
    if(s->variant){uint8_t b[8];wh_put64(b,s->variant);if(wh_rpc_call(&s->device->rpc,24,b,8,NULL,0))fatal("input variant destruction failed");}
    if(s->depth)release(&s->depth->obj);
    for(UINT i=0;i<s->table_count;i++)if(s->table[i].resource)release(&s->table[i].resource->obj);
    free(s->table);
    for(UINT i=0;i<2;i++)if(s->table_heaps[i])release(&s->table_heaps[i]->obj);
    for(UINT i=0;i<s->extra_count;i++)release(&s->extra[i]->obj);
    if(s->indirect_args)release(&s->indirect_args->obj);
    if(s->indirect_count)release(&s->indirect_count->obj);
    input_state_clear(&s->bindings);free(s);
}
/* Reset bindings without destroying commands already recorded against
 * retained snapshots. Shared by ClearState and full list recycling. */
static void clear_list_bindings(List *l){
    input_state_clear(&l->input);memset(l->graphics_tables,0,sizeof(l->graphics_tables));
    if(l->depth_target)release(&l->depth_target->obj);l->depth_target=NULL;l->stencil_ref=0;
    for(UINT i=0;i<l->extra_count;i++){release(&l->extra_targets[i]->obj);l->extra_targets[i]=NULL;}l->extra_count=0;
    for(unsigned i=0;i<2;i++){if(l->bound_heaps[i])release(&l->bound_heaps[i]->obj);l->bound_heaps[i]=NULL;}
    if(l->root)release(&l->root->obj);if(l->pipeline)release(&l->pipeline->obj);if(l->target)release(&l->target->obj);
    if(l->compute_root)release(&l->compute_root->obj);l->compute_root=NULL;
    if(l->uav)release(&l->uav->obj);l->uav=NULL;l->uav_offset=0;
    clear_args(&l->args);clear_graphics_args(&l->graphics);
    l->root=NULL;l->pipeline=NULL;l->target=NULL;l->mask=0;l->topology=0;l->has_viewport=l->has_scissor=0;
    memset(l->constants,0,sizeof(l->constants));
    memset(&l->viewport,0,sizeof(l->viewport));memset(&l->scissor,0,sizeof(l->scissor));
}
static void clear_list(List *l){
    clear_list_bindings(l);
    if(l->wait64_resource)release(&l->wait64_resource->obj);
    l->wait64_resource=NULL;l->wait64_offset=0;l->wait64_reference=0;l->wait64_position=0;
    for(unsigned i=0;i<l->count;i++){release(&l->copies[i].src->obj);release(&l->copies[i].dst->obj);}
    l->count=0;
    for(unsigned i=0;i<l->image_count;i++){input_snapshot_release(l->images[i].input);release(&l->images[i].image->obj);if(l->images[i].buffer)release(&l->images[i].buffer->obj);if(l->images[i].pipeline)release(&l->images[i].pipeline->obj);clear_graphics_args(&l->images[i].graphics);}
    l->image_count=0;
    for(unsigned i=0;i<l->dispatch_count;i++){typed_release(l->dispatches[i].typed);release(&l->dispatches[i].pipeline->obj);if(l->dispatches[i].uav)release(&l->dispatches[i].uav->obj);clear_args(&l->dispatches[i].args);}
    for(unsigned i=0;i<l->timestamp_count;i++){
        TimestampOp *op=&l->timestamps[i];if(op->heap)release(&op->heap->obj);
        if(op->dst)release(&op->dst->obj);
    }
    l->timestamp_count=0;
    if(l->timestamp_page)release(&l->timestamp_page->obj);
    l->timestamp_page=NULL;l->timestamp_next=0;
    l->dispatch_count=0;l->ordered_count=0;l->barrier_count=0;
}
static void init_obj(Obj *o,Slot *vt,unsigned kind,Device *parent){
    o->vt=vt;o->refs=1;o->kind=kind;o->parent=parent;
    if(parent)addref(&parent->obj);
}

static void trace_display_memory(const Resource *r,const char *event){
    if(!getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS")||!r->display_memory)return;
    uintptr_t begin=(uintptr_t)r->display_memory,end=begin+r->display_bytes,at=begin;
    SIZE_T committed=0,reserved=0;
    int complete=1;
    while(at<end){
        MEMORY_BASIC_INFORMATION m;
        if(!VirtualQuery((void *)at,&m,sizeof(m))){complete=0;break;}
        uintptr_t next=(uintptr_t)m.BaseAddress+m.RegionSize;
        if(next<=at){complete=0;break;}
        if(next>end)next=end;
        if(m.State==MEM_COMMIT)committed+=next-at;
        if(m.State==MEM_RESERVE)reserved+=next-at;
        at=next;
    }
    /* PSAPI_WORKING_SET_EX_INFORMATION is {PVOID, ULONG_PTR}; bit 0 is Valid. */
    typedef struct {void *address; ULONG_PTR attributes;} WorkingPage;
    typedef BOOL (WINAPI *QueryWorking)(HANDLE,void *,DWORD);
    HMODULE kernel=GetModuleHandleW(L"kernel32.dll");
    QueryWorking query_working=kernel?(QueryWorking)(Slot)GetProcAddress(kernel,"K32QueryWorkingSetEx"):NULL;
    SIZE_T resident=0;
    SYSTEM_INFO sys;GetSystemInfo(&sys);
    SIZE_T page=sys.dwPageSize;
    int ws_ok=query_working!=NULL&&page!=0&&begin%page==0;
    for(at=begin;ws_ok&&at<end;){
        WorkingPage entries[128];DWORD count=0;
        while(count<128&&at<end){entries[count].address=(void *)at;entries[count].attributes=0;++count;at+=page;}
        if(!query_working(GetCurrentProcess(),entries,count*(DWORD)sizeof(entries[0]))){ws_ok=0;break;}
        for(DWORD i=0;i<count;i++)if(entries[i].attributes&1u)resident+=page;
    }
    fprintf(stderr,"V07 DISPLAY_OWNERSHIP event=%s id=%llu guest_bytes=%llu committed=%llu reserved=%llu query_complete=%d working_set_valid=%d resident_estimate=%llu provider_pixel_copy=0\n",
        event,(unsigned long long)r->id,(unsigned long long)r->display_bytes,
        (unsigned long long)committed,(unsigned long long)reserved,complete,ws_ok,(unsigned long long)resident);
}
static ULONG WINAPI release(Obj *o){
    LONG n=InterlockedDecrement(&o->refs);if(n<0)fatal("reference count underflow");if(n)return (ULONG)n;
    Device *parent=o->parent;
    switch(o->kind){
    case DEV:{Device *d=(Device *)o;if(d->va_index.count||d->addressed_buffers||d->addressed_attachments||d->native_views||d->dword_mirrors||d->dword_mirror_count)fatal("live VA resources at device destruction");wh_va_clear(&d->va_index);if(wh_rpc_call(&d->rpc,2,NULL,0,NULL,0))fatal("native session close failed");wh_rpc_disconnect(&d->rpc);if(d->xmem){unsubscribe_backing(d);FreeLibrary(d->xmem);}break;}
    case RES:{Resource *r=(Resource *)o;
    if(r->dword_arena){
        AcquireSRWLockExclusive(&dword_mirror_lock);
        Resource **link=&parent->dword_mirrors;
        while(*link&&*link!=r)link=&(*link)->dword_next;
        if(*link!=r||!parent->dword_mirror_count)fatal("DWORD mirror owner missing");
        *link=r->dword_next;parent->dword_mirror_count--;
        ReleaseSRWLockExclusive(&dword_mirror_lock);
    }
    if(r->view_registered){
        AcquireSRWLockExclusive(&parent->addressed_lock);Resource **link=&parent->native_views;
        while(*link&&*link!=r)link=&(*link)->view_next;
        if(*link!=r)fatal("native view owner missing");*link=r->view_next;
        ReleaseSRWLockExclusive(&parent->addressed_lock);
    }if(r->retail_addressed||r->attachment_addressed||r->xg_addressed){
        AcquireSRWLockExclusive(&parent->addressed_lock);Resource **link=(r->attachment_addressed||r->xg_addressed)?&parent->addressed_attachments:&parent->addressed_buffers;
        while(*link&&*link!=r)link=&(*link)->addressed_next;
        if(*link!=r)fatal("addressed buffer missing");*link=r->addressed_next;ReleaseSRWLockExclusive(&parent->addressed_lock);
    }if(r->va&&!wh_va_remove(&parent->va_index,r->va,r))fatal("VA resource missing");if(r->mapped)fatal("release of mapped resource");uint8_t b[8];wh_put64(b,r->id);if(r->sparse_texture?sparse_texture_rpc(parent,5,r->id):wh_rpc_call(&parent->rpc,r->reserved?47:r->placed?28:image_dimension(r->desc.Dimension)?22:15,b,8,NULL,0))fatal("resource destruction failed");if(r->backing){wh_mapping_detach(&r->mapping);wh_backing_release(r->backing);free(r->backing);}if(FAILED(wh_virtual_dword_release(&r->virtual_dword)))fatal("virtual DWORD lease release failed");if(r->reserved){uint64_t n=r->sparse_texture?r->sparse_texture->total:r->desc.Width/WH_PAGE;for(uint64_t i=0;i<n;i++)if(r->tile_refs[i])release(&r->tile_refs[i]->obj);free(r->tile_refs);free(r->sparse_texture);}if(r->placed_pool)release(&r->placed_pool->obj);if(r->display_memory){trace_display_memory(r,"release");r->display_free(r->display_memory,WH_DISPLAY_ATTRIBUTES);FreeLibrary(r->display_module);}break;}
    case HEAP:{
        Heap *h=(Heap *)o;
        AcquireSRWLockExclusive(&parent->heap_lock);
        Heap **link=&parent->heaps;
        while(*link&&*link!=h)link=&(*link)->next;
        if(!*link)fatal("descriptor heap missing");
        *link=h->next;parent->descriptor_count-=h->desc.NumDescriptors;
        ReleaseSRWLockExclusive(&parent->heap_lock);
        if(!h->free_arena||h->desc.Type==D3D12_DESCRIPTOR_HEAP_TYPE_RTV||h->desc.Type==D3D12_DESCRIPTOR_HEAP_TYPE_DSV)
            for(UINT i=0;i<h->desc.NumDescriptors;i++)
                if(h->slots[i].resource)release(&h->slots[i].resource->obj);
        if(h->free_arena){
            h->free_arena((void *)(uintptr_t)h->base,WH_DESCRIPTOR_ATTRIBUTES);
            FreeLibrary(h->arena_module);
        }
        break;
    }
    case MEMHEAP:{MemoryHeap *h=(MemoryHeap *)o;uint8_t b[8];wh_put64(b,h->id);if(h->sparse_id?sparse_texture_rpc(parent,7,h->sparse_id):h->id?wh_rpc_call(&parent->rpc,h->image_heap?55:h->tile_pool?50:26,b,8,NULL,0):0)fatal("memory heap destruction failed");break;}
    case FENCE:wh_fence_destroy(&((Fence *)o)->backing);break;
    case QUERYHEAP:{NativeQueryHeap *h=(NativeQueryHeap *)o;uint8_t b[8];wh_put64(b,h->id);if(wh_rpc_call(&parent->rpc,66,b,8,NULL,0))fatal("query heap destruction failed");break;}
    case COMMANDSIGNATURE:{NativeCommandSignature *sig=(NativeCommandSignature *)o;if(sig->root)release(sig->root);break;}
    case ROOT:break;
    case PIPELINE:{Pipeline *p=(Pipeline *)o;
        if(p->raw_pair){
            if(p->id||p->compute)fatal("invalid raw observation pipeline identity");
            AcquireSRWLockExclusive(&raw_pair_lock);
            int retired=wh_raw_pair_release(&raw_pair_pool,p->raw_owner);
            ReleaseSRWLockExclusive(&raw_pair_lock);
            if(!retired)fatal("invalid raw observation pair ownership");
        }else{uint8_t b[8];wh_put64(b,p->id);if(wh_rpc_call(&parent->rpc,p->compute?37:24,b,8,NULL,0))fatal("pipeline destruction failed");}
        free(p->raw_profile);free(p->input);free(p->table_plan);release(&p->root->obj);break;}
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
    case DEV:return equal(iid,&IID_ID3D12Device) || (o->vt==retail_device_vt && equal(iid,&xbox_device11));
    case RES:return equal(iid,&IID_ID3D12Resource);
    case ALLOC:return equal(iid,&IID_ID3D12CommandAllocator);
    case LIST:return (o->vt==retail_list6_vt && equal(iid,&xbox_list6))||equal(iid,&IID_ID3D12GraphicsCommandList)||equal(iid,&IID_ID3D12CommandList);
    case QUEUE:return equal(iid,&IID_ID3D12CommandQueue);
    case FENCE:return equal(iid,&IID_ID3D12Fence);
    case HEAP:return equal(iid,&IID_ID3D12DescriptorHeap);
    case MEMHEAP:return equal(iid,&IID_ID3D12Heap);
    case QUERYHEAP:return equal(iid,&IID_ID3D12QueryHeap);
    case COMMANDSIGNATURE:return equal(iid,&IID_ID3D12CommandSignature);
    case ROOT:return equal(iid,&IID_ID3D12RootSignature);
    case PIPELINE:return equal(iid,&IID_ID3D12PipelineState);
    default:return 0;
    }
}
static HRESULT WINAPI query(Obj *o,const GUID *iid,void **out){
    if(!out)return wh_xdxr_trace_hr(__func__,__LINE__,E_POINTER);
    *out=NULL;
    if(!iid)return wh_xdxr_trace_hr(__func__,__LINE__,E_POINTER);
    if(!supports(o,iid)){
        if(InterlockedCompareExchange(&wh_xdxr_trace_active,0,0)&&InterlockedCompareExchange(&wh_xdxr_trace_count,0,0)<256){
            fprintf(stderr,"V07 POST_ROOT_QI kind=%u iid=%08lx-%04x-%04x-%02x%02x-%02x%02x%02x%02x%02x%02x\n",o->kind,(unsigned long)iid->Data1,(unsigned)iid->Data2,(unsigned)iid->Data3,(unsigned)iid->Data4[0],(unsigned)iid->Data4[1],(unsigned)iid->Data4[2],(unsigned)iid->Data4[3],(unsigned)iid->Data4[4],(unsigned)iid->Data4[5],(unsigned)iid->Data4[6],(unsigned)iid->Data4[7]);
        }
        return wh_xdxr_trace_hr(__func__,__LINE__,E_NOINTERFACE);
    }
    addref(o);*out=o;return wh_xdxr_trace_hr(__func__,__LINE__,S_OK);
}
static HRESULT WINAPI get_private(Obj *o,const GUID *g,UINT *n,void *data){(void)o;(void)g;(void)n;(void)data;return wh_xdxr_trace_hr(__func__,__LINE__,E_NOTIMPL);}
static HRESULT WINAPI set_private(Obj *o,const GUID *g,UINT n,const void *data){(void)o;(void)g;(void)n;(void)data;return wh_xdxr_trace_hr(__func__,__LINE__,E_NOTIMPL);}
static HRESULT WINAPI set_interface(Obj *o,const GUID *g,const void *p){(void)o;(void)g;(void)p;return wh_xdxr_trace_hr(__func__,__LINE__,E_NOTIMPL);}
static HRESULT WINAPI set_name(Obj *o,const WCHAR *s){(void)o;(void)s;return wh_xdxr_trace_hr(__func__,__LINE__,E_NOTIMPL);}
static HRESULT WINAPI get_device(Obj *o,const GUID *iid,void **out){return query(&o->parent->obj,iid,out);}
static HRESULT check_output(const GUID *iid,const GUID *expected,void **out){
    if(!out)return wh_xdxr_trace_hr(__func__,__LINE__,E_POINTER);
    *out=NULL;if(!iid)return wh_xdxr_trace_hr(__func__,__LINE__,E_POINTER);
    return equal(iid,expected)?S_OK:E_NOINTERFACE;
}
static HRESULT WINAPI native_create_query_heap(Device *d,const D3D12_QUERY_HEAP_DESC *desc,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12QueryHeap,out);if(FAILED(hr))return hr;
    if(!desc)return E_INVALIDARG;
    fprintf(stderr,"V07 QUERY_HEAP_REQUEST type=%u count=%u node=%u\n",(unsigned)desc->Type,desc->Count,desc->NodeMask);fflush(stderr);
    if(!desc->Count||desc->Count>65536||desc->NodeMask>1)return E_INVALIDARG;
    if(desc->Type!=D3D12_QUERY_HEAP_TYPE_OCCLUSION&&desc->Type!=D3D12_QUERY_HEAP_TYPE_TIMESTAMP&&(unsigned)desc->Type!=5)return E_NOTIMPL;
    NativeQueryHeap *q=calloc(1,sizeof(*q));if(!q)return E_OUTOFMEMORY;
    uint8_t b[12],r[8];wh_put32(b,(uint32_t)desc->Type);wh_put32(b+4,desc->Count);wh_put32(b+8,desc->NodeMask);
    hr=status(wh_rpc_call(&d->rpc,65,b,sizeof(b),r,sizeof(r)));
    if(FAILED(hr)){free(q);return hr;}
    q->id=wh_get64(r);q->desc=*desc;init_obj(&q->obj,native_query_vt,QUERYHEAP,d);*out=q;
    fprintf(stderr,"V07 QUERY_HEAP_CREATED id=%llu type=%u count=%u\n",(unsigned long long)q->id,(unsigned)desc->Type,desc->Count);fflush(stderr);return S_OK;
}
/* Single-action signatures have no Vulkan allocation or pipeline side effect.
 * Keep the original argument type and stride, including Xbox extension kinds.
 * This admits object creation only, not indirect execution. */
static HRESULT WINAPI native_create_command_signature(Device *d,const D3D12_COMMAND_SIGNATURE_DESC *desc,void *guest_root,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12CommandSignature,out);if(FAILED(hr))return hr;
    if(!desc)return E_INVALIDARG;
    fprintf(stderr,"V07 COMMAND_SIGNATURE_REQUEST stride=%u count=%u node=%u root=%u\n",desc->ByteStride,desc->NumArgumentDescs,desc->NodeMask,guest_root!=NULL);fflush(stderr);
    if(!desc->NumArgumentDescs||!desc->pArgumentDescs||!desc->ByteStride||(desc->ByteStride&3)||desc->NodeMask>1)return E_INVALIDARG;
    if(desc->NumArgumentDescs!=1)return E_NOTIMPL;
    const UINT guest=(UINT)desc->pArgumentDescs[0].Type;
    UINT kind=guest,min=0;
    /* D3D12_INDIRECT_ARGUMENT_TYPE numerical values, including the two
     * reviewed Xbox-specific aliases. Do not read unused union bytes. */
    switch(guest){
      case 0:min=16;break; /* DRAW */
      case 1:min=20;break; /* DRAW_INDEXED */
      case 2:min=12;break; /* DISPATCH */
      case 9:min=104;break; /* DISPATCH_RAYS */
      case 10:min=12;break; /* DISPATCH_MESH */
      case 105:if(desc->ByteStride!=12)return E_NOTIMPL;kind=2;min=12;break;
      case 107:if(desc->ByteStride!=16)return E_NOTIMPL;kind=10;min=16;break;
      default:fprintf(stderr,"V07 COMMAND_SIGNATURE_REJECT kind=%u reason=unsupported_kind\n",guest);fflush(stderr);return E_NOTIMPL;
    }
    if(desc->ByteStride<min)return E_INVALIDARG;
    Obj *root=(Obj *)guest_root;
    if(root&&(guest!=9||desc->ByteStride!=104||root->kind!=ROOT||root->parent!=d))return E_INVALIDARG;
    NativeCommandSignature *sig=calloc(1,sizeof(*sig));if(!sig)return E_OUTOFMEMORY;
    sig->stride=desc->ByteStride;sig->guest_kind=guest;sig->native_kind=kind;sig->node=desc->NodeMask;sig->root=root;
    if(root)addref(root);
    init_obj(&sig->obj,native_command_signature_vt,COMMANDSIGNATURE,d);*out=sig;
    fprintf(stderr,"V07 COMMAND_SIGNATURE_CREATED kind=%u native_kind=%u stride=%u execution_qualified=0\n",guest,kind,sig->stride);fflush(stderr);return S_OK;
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
    if(desc->Flags!=D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS&&!d->inline_roots&&!d->input_assembly)return 1;
    return (d->compute_enabled||d->input_assembly)&&desc->Width<=runtime_resource_limit()&&vm_range_fits(d->next_va,(desc->Width+65535)&~UINT64_C(65535))&&wh_va_reserve(&d->va_index);
}
static void assign_va(Device *d,Resource *r){
    if(r->desc.Flags!=D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS&&!d->inline_roots&&!d->input_assembly)return;
    r->va=d->next_va;d->next_va+=(r->desc.Width+65535)&~UINT64_C(65535);
    if(!wh_va_append(&d->va_index,r->va,r->desc.Width,r))fatal("VA index publication failed");
}
static unsigned color_texel(DXGI_FORMAT format);
/* Typed formats: DXGI -> GFX10 IMG_FORMAT, component byte extent/count.
 * Codes from Mesa gfx10-rsrc.json; XG tile geometry from pinned color Plane.
 * New types remain restricted to no-metadata non-render-target single tiles. */
/* One registry, separate metadata and qualified execution admission. */
static unsigned retail_format_lookup(DXGI_FORMAT format,unsigned *bytes,unsigned *components,unsigned mode){
    switch((unsigned)format){
#define WH_FORMAT(dxgi,vk,extent,gfx,channels,execution,xg,general,clear,storage) case dxgi: if(mode==0||(mode==1&&execution)||(mode==2&&xg)||(mode==3&&general)||(mode==4&&clear)||(mode==5&&xg&&storage)){*bytes=extent;*components=channels;return gfx;}break;
#include "retail-formats.def"
#undef WH_FORMAT
    default:break;
    }
    *bytes=0;*components=0;return 0;
}
static unsigned retail_typed_format(DXGI_FORMAT format,unsigned *bytes,unsigned *components){return retail_format_lookup(format,bytes,components,1);}
static unsigned retail_metadata_format(DXGI_FORMAT format,unsigned *bytes,unsigned *components){return retail_format_lookup(format,bytes,components,2);}
static int retail_typed_tile(const D3D12_RESOURCE_DESC *d){
    unsigned bytes,components;
    if(!d||!retail_typed_format(d->Format,&bytes,&components)||!d->Width||!d->Height)return 0;
    const unsigned w=bytes<=2?64:bytes<=8?32:16;
    const unsigned h=4096/(w*bytes);
    return d->Width<=w&&d->Height<=h;
}
static int retail_volume_tile(const D3D12_RESOURCE_DESC *d){
    unsigned bytes,components,w,h,z;
    if(!d||!retail_typed_format(d->Format,&bytes,&components)||!d->Width||!d->Height||!d->DepthOrArraySize)return 0;
    switch(bytes){case 1:w=16;h=16;z=16;break;case 2:w=8;h=16;z=16;break;case 4:w=8;h=16;z=8;break;case 8:w=8;h=8;z=8;break;case 16:w=4;h=8;z=8;break;default:return 0;}
    return d->Width<=w&&d->Height<=h&&d->DepthOrArraySize<=z;
}
static int retail_legacy_color(DXGI_FORMAT format){
    switch((unsigned)format){case 10:case 24:case 26:case 28:case 29:case 61:case 87:case 91:return 1;default:return 0;}
}

/* Observed layout 261 with disabled metadata, following pinned TuxBox
 * color_plane normalization. Do not change flags of unrelated resources. */
static size_t retail_xg_bytes(const D3D12_RESOURCE_DESC *d){
    if(!d||(d->Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE2D&&d->Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE3D)||d->MipLevels!=1||
       d->SampleDesc.Count!=1||d->SampleDesc.Quality||(UINT)d->Layout!=261||(UINT)d->Flags!=0x00300000u||
       (d->Alignment&&d->Alignment!=4096))return 0;
    if(d->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE3D)return retail_volume_tile(d)?4096:0;
    if(!d->DepthOrArraySize||d->DepthOrArraySize>64)return 0;
    if(d->Width==256&&d->Height==128&&d->Format==DXGI_FORMAT_R8_UNORM)return (size_t)32768*d->DepthOrArraySize;
    if(retail_typed_tile(d))return (size_t)4096*d->DepthOrArraySize;
    return 0;
}
/* Linear color layouts support native alpha-only images without admitting
 * the format into the legacy tiled or storage-image whitelist. */
static unsigned retail_linear_format(const D3D12_RESOURCE_DESC *d,unsigned *bytes,unsigned *channels){
    if((d->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE1D||d->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D)&&d->Format==DXGI_FORMAT_A8_UNORM)
        return retail_format_lookup(d->Format,bytes,channels,0);
    return retail_typed_format(d->Format,bytes,channels);
}
static int retail_linear_desc(const D3D12_RESOURCE_DESC *d){
    unsigned bytes,channels;
    if(!d||(UINT)d->Layout!=256||!d->Width||d->Width>16384||!d->Height||d->Height>16384||
       d->SampleDesc.Count!=1||d->SampleDesc.Quality||((UINT)d->Flags&~0x00300004u)||
       ((d->Flags&D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)&&(d->Format==DXGI_FORMAT_R8G8B8A8_UNORM_SRGB||d->Format==DXGI_FORMAT_R9G9B9E5_SHAREDEXP||d->Format==DXGI_FORMAT_A8_UNORM))||
       (d->Alignment&&d->Alignment!=256&&d->Alignment!=4096&&d->Alignment!=65536)||
       !retail_linear_format(d,&bytes,&channels))return 0;
    if(d->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D){
        uint64_t pitch=(d->Width*bytes+255u)&~UINT64_C(255);
        return d->DepthOrArraySize==1&&d->MipLevels==1&&pitch*d->Height<=16u*1024*1024-256u&&
               !(d->Flags&D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
    }
    return d->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE1D&&d->Height==1&&
        d->DepthOrArraySize&&d->DepthOrArraySize<=3&&d->MipLevels&&d->MipLevels<=3&&
        (d->Width>>(d->MipLevels-1));
}
static void retail_linear_wire(uint8_t b[36],const D3D12_RESOURCE_DESC *d){
    wh_put32(b,(UINT)d->Width);wh_put32(b+4,d->DepthOrArraySize);wh_put32(b+8,d->MipLevels);wh_put32(b+12,d->Format);
    wh_put32(b+16,d->Dimension);wh_put32(b+20,d->Height);wh_put32(b+24,d->Flags);wh_put64(b+28,d->Alignment);
}
static int retail_xg_desc(const D3D12_RESOURCE_DESC *d){
    const char *control=getenv("WORMHOLE_NATIVE_XG_CONTROL");
    return (getenv("WORMHOLE_NATIVE_RETAIL_PSO")||(control&&!strcmp(control,"1")))&&(retail_linear_desc(d)||retail_xg_bytes(d)!=0);
}
/* Layout 258 uses its own bounded addressed projection and transfer path.
 * Metadata queries may describe larger images than execution supports. */
static int retail_microtile_query_desc(const D3D12_RESOURCE_DESC *d){
    unsigned bytes,components;
    return d&&d->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D&&d->Width&&d->Width<=16384&&
        d->Height&&d->Height<=16384&&d->DepthOrArraySize==1&&d->MipLevels==1&&
        retail_typed_format(d->Format,&bytes,&components)&&bytes==4&&d->SampleDesc.Count==1&&!d->SampleDesc.Quality&&
        (UINT)d->Layout==258&&(!d->Alignment||d->Alignment==256)&&
        ((UINT)d->Flags==0x00300000u||((UINT)d->Flags==0x00300004u&&d->Format!=29&&d->Format!=67));
}
static int retail_microtile_execution_desc(const D3D12_RESOURCE_DESC *d){
    return retail_microtile_query_desc(d)&&((d->Width+7)/8)*(((uint64_t)d->Height+7)/8)<=16384;
}
static HRESULT retail_microtile_query(Device *d,const D3D12_RESOURCE_DESC *desc,uint64_t *size,uint64_t *alignment){
    if(!retail_microtile_query_desc(desc))return E_NOTIMPL;
    uint8_t b[28],result[16];
    wh_put32(b,(UINT)desc->Width);wh_put32(b+4,desc->Height);
    wh_put32(b+8,(UINT)desc->Format);wh_put32(b+12,(UINT)desc->Layout);
    wh_put32(b+16,(UINT)desc->Flags);wh_put64(b+20,desc->Alignment);
    HRESULT hr=status(wh_rpc_call(&d->rpc,68,b,sizeof(b),result,sizeof(result)));
    if(FAILED(hr))return hr;
    uint64_t expected=((desc->Width+7)/8)*(((uint64_t)desc->Height+7)/8)*256;
    *size=wh_get64(result);*alignment=wh_get64(result+8);
    if(*size!=expected||*alignment!=256)return E_FAIL;
    fprintf(stderr,"V07 MICROTILE_ALLOCATION format=%u layout=258 width=%llu height=%u size=%llu alignment=%llu metadata_only=1\n",
        (UINT)desc->Format,(unsigned long long)desc->Width,desc->Height,(unsigned long long)*size,(unsigned long long)*alignment);
    return S_OK;
}
/* Metadata admission does not authorize creation, aliasing or GPU access.
 * Preserve all qualified XG execution routes and use the general backing
 * query for additional legal typed 2D shapes. */
static int typed_xg_query_desc(const D3D12_RESOURCE_DESC *d){
    unsigned bytes,components;
    if(!d||d->Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE2D||
       !d->Width||d->Width>16384||!d->Height||d->Height>16384||
       !d->DepthOrArraySize||d->DepthOrArraySize>2048||!d->MipLevels||d->MipLevels>15||
       ((d->Width>>(d->MipLevels-1))==0&&(d->Height>>(d->MipLevels-1))==0)||
       d->SampleDesc.Count!=1||d->SampleDesc.Quality||
       !retail_metadata_format(d->Format,&bytes,&components))return 0;
    const unsigned layout=(unsigned)d->Layout,flags=(unsigned)d->Flags;
    if(layout==261)return (!d->Alignment||d->Alignment==4096)&&(flags==0||flags==0x00300000u);
    if(layout<256||layout>258)return 0;
    return (!d->Alignment||d->Alignment==256||
        d->Alignment==4096)&&!(flags&~0x00300004u)&&
        (!(flags&4u)||retail_format_lookup(d->Format,&bytes,&components,5));
}
/* The generalized projected XG plane is not inherently multi-mip.
 * Preserve the qualified compact 4-byte microtile path; use the exact
 * backing geometry of the general implementation for other layout-258
 * planes. No native image is treated as directly coherent CPU memory. */
static int typed_mip_plane(const D3D12_RESOURCE_DESC *d){
    return typed_xg_query_desc(d)&&d->DepthOrArraySize<=64&&
        (d->MipLevels>1||((UINT)d->Layout==258&&!retail_microtile_execution_desc(d))||((UINT)d->Layout==257&&d->Alignment==4096));
}
/* Native-owned multi-mip 2D textures use physical VkImage requirements.
 * They never acquire or project an external console tiled allocation. */
static int native_bc_format(DXGI_FORMAT format,UINT *bytes){
    UINT block;
    switch((UINT)format){
    case 71:    case 72:    case 74:    case 75:    case 77:    case 78:    case 80:    case 81:    case 83:    case 84:    case 95:    case 96:    case 98:    case 99:break;
    default:return 0;
    }
    return wh_fp_format((UINT)format,&block,bytes)&&block==4;
}
static int native_bc_desc(const D3D12_RESOURCE_DESC *d){
    UINT bytes;
    if(!d||!native_bc_format(d->Format,&bytes)||d->Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE2D||
       d->Layout!=D3D12_TEXTURE_LAYOUT_UNKNOWN||!d->Width||d->Width>16384||!d->Height||d->Height>16384||
       !d->DepthOrArraySize||d->DepthOrArraySize>64||!d->MipLevels||d->MipLevels>15||
       (!(d->Width>>(d->MipLevels-1))&&!(d->Height>>(d->MipLevels-1)))||
       d->SampleDesc.Count!=1||d->SampleDesc.Quality||((UINT)d->Flags&~0x00300000u)||
       (d->Alignment&&d->Alignment!=4096&&d->Alignment!=65536))return 0;
    return d->Alignment!=4096||((d->Width+3)/4)*(((uint64_t)d->Height+3)/4)*bytes*d->DepthOrArraySize<=65536;
}
static int native_mip_plane(const D3D12_RESOURCE_DESC *d){
    if(native_bc_desc(d))return 1;
    unsigned bytes,components;
    if(!d||d->Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE2D||d->Layout!=D3D12_TEXTURE_LAYOUT_UNKNOWN||
       !d->Width||d->Width>16384||!d->Height||d->Height>16384||
       !d->DepthOrArraySize||d->DepthOrArraySize>64||d->MipLevels<2||d->MipLevels>15||
       (!(d->Width>>(d->MipLevels-1))&&!(d->Height>>(d->MipLevels-1)))||
       d->SampleDesc.Count!=1||d->SampleDesc.Quality||
       (d->Alignment&&d->Alignment!=65536)||((UINT)d->Flags&~0x00300004u)||
       !retail_metadata_format(d->Format,&bytes,&components))return 0;
    return !(d->Flags&4u)||retail_format_lookup(d->Format,&bytes,&components,5);
}
static int subresource_plane(const D3D12_RESOURCE_DESC *d){
    return native_mip_plane(d)||typed_mip_plane(d);
}
static void typed_xg_wire(uint8_t b[36],const D3D12_RESOURCE_DESC *desc){
    wh_put32(b,(UINT)desc->Width);wh_put32(b+4,desc->Height);
    wh_put32(b+8,desc->DepthOrArraySize);wh_put32(b+12,desc->MipLevels);
    wh_put32(b+16,(UINT)desc->Format);wh_put32(b+20,(UINT)desc->Layout);
    wh_put32(b+24,(UINT)desc->Flags);wh_put64(b+28,desc->Alignment);
}
static HRESULT native_mip_requirements(Device *d,const D3D12_RESOURCE_DESC *desc,uint64_t *size,uint64_t *alignment){
    if(!native_mip_plane(desc))return E_NOTIMPL;
    uint8_t b[36],result[16];typed_xg_wire(b,desc);
    HRESULT hr=status(wh_rpc_call(&d->rpc,98,b,sizeof(b),result,sizeof(result)));
    if(FAILED(hr))return hr;
    *size=wh_get64(result);*alignment=wh_get64(result+8);
    if(!*size||*size==UINT64_MAX||!(*alignment)||(*alignment&(*alignment-1))||*size%*alignment||
       (desc->Alignment==4096?*alignment!=4096:*alignment<65536))return E_FAIL;
    return S_OK;
}
static HRESULT typed_xg_query(Device *d,const D3D12_RESOURCE_DESC *desc,uint64_t *size,uint64_t *alignment){
    if(!typed_xg_query_desc(desc))return E_NOTIMPL;
    uint8_t b[36],result[16];typed_xg_wire(b,desc);
    HRESULT hr=status(wh_rpc_call(&d->rpc,92,b,sizeof(b),result,sizeof(result)));
    if(FAILED(hr))return hr;
    unsigned texel=0,components=0;if(!retail_metadata_format(desc->Format,&texel,&components))return E_INVALIDARG;
    uint64_t minimum=0;
    for(UINT mip=0;mip<desc->MipLevels;mip++){
        uint64_t w=desc->Width>>mip,h=(uint64_t)desc->Height>>mip;
        minimum+=(w?w:1)*(h?h:1)*texel*desc->DepthOrArraySize;
    }
    *size=wh_get64(result);*alignment=wh_get64(result+8);
    const uint64_t expected=(UINT)desc->Layout==261||desc->Alignment==4096?4096:256;
    if(*size<minimum||*alignment!=expected||*size%expected)return E_FAIL;
    if(desc->Alignment==4096&&(UINT)desc->Layout!=261&&*size>65536)return E_FAIL;
    fprintf(stderr,"V07 GENERAL_XG_ALLOCATION format=%u layout=%u width=%llu height=%u layers=%u mips=%u size=%llu alignment=%llu metadata_only=1\n",
        (unsigned)desc->Format,(unsigned)desc->Layout,(unsigned long long)desc->Width,desc->Height,
        (unsigned)desc->DepthOrArraySize,(unsigned)desc->MipLevels,(unsigned long long)*size,(unsigned long long)*alignment);
    return S_OK;
}
static HRESULT retail_xg_requirements(Device *d,const D3D12_RESOURCE_DESC *desc,uint64_t *size,uint64_t *alignment){
    if(typed_mip_plane(desc))return typed_xg_query(d,desc,size,alignment);
    if(retail_microtile_execution_desc(desc))return retail_microtile_query(d,desc,size,alignment);
    if(!retail_xg_desc(desc))return E_NOTIMPL;
    if(retail_linear_desc(desc)){
        uint8_t b[36],r[16];retail_linear_wire(b,desc);
        HRESULT hr=status(wh_rpc_call(&d->rpc,75,b,sizeof(b),r,sizeof(r)));if(FAILED(hr))return hr;
        *size=wh_get64(r);*alignment=wh_get64(r+8);
        return *size&&*size<=16u*1024*1024-256u&&*size%256==0&&*alignment==(desc->Alignment>256?desc->Alignment:256)?S_OK:E_FAIL;
    }
    uint8_t b[36],result[16];wh_put32(b,(UINT)desc->Width);wh_put32(b+4,desc->Height);
    const int volume=desc->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE3D;
    const int array=!volume&&desc->DepthOrArraySize>1;
    unsigned at=8;if(volume||array){wh_put32(b+at,desc->DepthOrArraySize);at+=4;}
    wh_put32(b+at,(UINT)desc->Format);wh_put32(b+at+4,(UINT)desc->Layout);wh_put32(b+at+8,(UINT)desc->Flags);wh_put64(b+at+12,desc->Alignment);
    if(array)wh_put32(b+at+20,2);
    HRESULT hr=status(wh_rpc_call(&d->rpc,68,b,at+20+(array?4:0),result,sizeof(result)));
    if(FAILED(hr))return hr;*size=wh_get64(result);*alignment=wh_get64(result+8);
    if(*size!=retail_xg_bytes(desc)||*alignment!=4096)return E_FAIL;return S_OK;
}
static HRESULT retail_xg_create_native(Device *d,const D3D12_RESOURCE_DESC *desc,uint8_t result[8]){
    if(typed_mip_plane(desc)){uint8_t b[36];typed_xg_wire(b,desc);return status(wh_rpc_call(&d->rpc,94,b,sizeof(b),result,8));}
    if(retail_microtile_execution_desc(desc)){
        uint8_t b[16];wh_put32(b,(UINT)desc->Width);wh_put32(b+4,desc->Height);
        wh_put32(b+8,(UINT)desc->Format);wh_put32(b+12,(UINT)desc->Flags);
        return status(wh_rpc_call(&d->rpc,88,b,sizeof(b),result,8));
    }
    if(retail_linear_desc(desc)){
        uint8_t b[36];retail_linear_wire(b,desc);
        return status(wh_rpc_call(&d->rpc,76,b,sizeof(b),result,8));
    }
    uint8_t b[20];wh_put32(b,(UINT)desc->Width);wh_put32(b+4,desc->Height);
    const int volume=desc->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE3D;
    const int array=!volume&&desc->DepthOrArraySize>1;
    wh_put32(b+8,(volume||array)?desc->DepthOrArraySize:(UINT)desc->Format);wh_put32(b+12,(volume||array)?(UINT)desc->Format:0);
    if(array)wh_put32(b+16,2);
    return status(wh_rpc_call(&d->rpc,(volume||array)?72:20,b,array?20:16,result,8));
}
/* Typed no-metadata single-tile profile. Small native placement is
 * checked independently against the real VkImage requirements. */
static int retail_small_rgba(const D3D12_RESOURCE_DESC *desc){
    unsigned bytes,components;
    return desc&&desc->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D&&
        retail_typed_format(desc->Format,&bytes,&components)&&desc->Width&&desc->Height&&desc->Width<=16384&&desc->Height<=16384&&
        desc->DepthOrArraySize>=1&&desc->DepthOrArraySize<=64&&desc->Width*desc->Height*bytes*desc->DepthOrArraySize<=65536&&
        desc->MipLevels==1&&
        desc->SampleDesc.Count==1&&!desc->SampleDesc.Quality&&desc->Layout==D3D12_TEXTURE_LAYOUT_UNKNOWN&&
        (UINT)desc->Flags==0x00300000u;
}
static int texture_line_desc(const D3D12_RESOURCE_DESC *d){
    unsigned bytes,channels;
    if(!d||d->Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE1D||!d->Width||d->Width>16384||d->Height!=1||
       !d->DepthOrArraySize||d->DepthOrArraySize>64||!d->MipLevels||d->MipLevels>15||(d->Width>>(d->MipLevels-1))==0||
       d->SampleDesc.Count!=1||d->SampleDesc.Quality||d->Layout!=D3D12_TEXTURE_LAYOUT_UNKNOWN||
       !(d->Format==DXGI_FORMAT_A8_UNORM?retail_format_lookup(d->Format,&bytes,&channels,0):
           retail_typed_format(d->Format,&bytes,&channels)))return 0;
    const UINT flags=(UINT)d->Flags;
    if(flags!=0&&flags!=0x00300000u&&flags!=D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)return 0;
    if(d->Format==DXGI_FORMAT_A8_UNORM&&(flags&4u))return 0;
    if((flags&D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)&&(d->Format==DXGI_FORMAT_R8G8B8A8_UNORM_SRGB||d->Format==DXGI_FORMAT_R9G9B9E5_SHAREDEXP))return 0;
    return !d->Alignment||d->Alignment==65536||(d->Alignment==4096&&d->Width*bytes*d->DepthOrArraySize<=65536);
}
/* Small native planes used by the reflected float image-table profile. */
static int texture_float_plane(const D3D12_RESOURCE_DESC *d){
    return d&&d->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D&&d->Format==DXGI_FORMAT_R32G32B32A32_FLOAT&&
        d->Layout==D3D12_TEXTURE_LAYOUT_UNKNOWN&&d->DepthOrArraySize==1&&d->MipLevels==1&&
        d->SampleDesc.Count==1&&!d->SampleDesc.Quality&&d->Width&&d->Width<=4096&&d->Height&&
        d->Width*d->Height<=4096&&(!d->Flags||d->Flags==D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
}
static int texture_integer_color(DXGI_FORMAT format,unsigned *bits,int *signed_value){
    unsigned bytes,components;
    if(!retail_format_lookup(format,&bytes,&components,3))return 0;
    unsigned kind=wh_integer_class((unsigned)format);
    if(kind==WH_CLEAR_NONE)return 0;
    *signed_value=kind==WH_CLEAR_SINT;
    *bits=bytes*8/components;return 1;
}
static int texture_integer_clear(DXGI_FORMAT format,FLOAT value){
    unsigned bits;int sign;
    if(!texture_integer_color(format,&bits,&sign))return value>=0&&value<=1;
    const int64_t lo=sign?-(INT64_C(1)<<(bits-1)):0;
    const int64_t hi=sign?(INT64_C(1)<<(bits-1))-1:(INT64_C(1)<<bits)-1;
    const double v=value;
    return v>=lo&&v<=hi&&(double)(int64_t)v==v;
}
/* One semantic plan shared by allocation, committed/placed creation,
 * addressed ownership, and usage serialization. Legacy special routes
 * remain separate until independently qualified. */
static struct wh_native_resource_plan native_resource_plan(const D3D12_RESOURCE_DESC *d){
    if(!d)return (struct wh_native_resource_plan){0};
    return wh_native_resource_plan((unsigned)d->Dimension,d->Width,d->Height,
        d->DepthOrArraySize,d->MipLevels,(unsigned)d->Format,d->SampleDesc.Count,
        d->SampleDesc.Quality,(unsigned)d->Layout,d->Alignment,(unsigned)d->Flags);
}
static int texture_native_plane(const D3D12_RESOURCE_DESC *d){
    return native_resource_plan(d).profile!=WH_RESOURCE_REJECT;
}
static int texture_alignment(const D3D12_RESOURCE_DESC *desc){
    return !desc->Alignment||desc->Alignment==65536||(desc->Alignment==4096&&retail_small_rgba(desc));
}
/* Native images track initialization separately from guest state, so
 * explicit COMMON transitions do not claim that discarded contents exist. */
static int texture_state(D3D12_RESOURCE_STATES state,int target){
    return state==D3D12_RESOURCE_STATE_COMMON||state==D3D12_RESOURCE_STATE_COPY_DEST||
        state==D3D12_RESOURCE_STATE_COPY_SOURCE||(target&&state==D3D12_RESOURCE_STATE_RENDER_TARGET);
}
/* Resolve states are legal only for the native UNKNOWN-layout profile. */
static int texture_state_with_resolve(const D3D12_RESOURCE_DESC *desc,D3D12_RESOURCE_STATES state,int target){
    if(texture_state(state,target))return 1;
    if(native_bc_desc(desc)){
        const UINT shader=D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE|D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
        return state&&!(state&~shader);
    }
    if(texture_native_plane(desc)||subresource_plane(desc)){
        const UINT shader=D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE|D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
        if((state==D3D12_RESOURCE_STATE_UNORDERED_ACCESS&&(desc->Flags&D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS))||
           (state&&!(state&~shader)&&!(desc->Flags&D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE)))return 1;
    }
    if(desc->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE1D||retail_linear_desc(desc)||texture_float_plane(desc)||retail_microtile_execution_desc(desc)){
        const UINT shader=D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE|D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
        return (state==D3D12_RESOURCE_STATE_UNORDERED_ACCESS&&(desc->Flags&D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS))||
               ((state&~shader)==0&&!(desc->Flags&D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE));
    }
    if(desc->Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE2D||desc->Layout!=D3D12_TEXTURE_LAYOUT_UNKNOWN)return 0;
    return (desc->SampleDesc.Count==1&&state==D3D12_RESOURCE_STATE_RESOLVE_DEST)||
           (desc->SampleDesc.Count>1&&target&&state==D3D12_RESOURCE_STATE_RESOLVE_SOURCE);
}
/* Reviewed Xbox no-metadata RT/UAV combination.
 * Only native-owned textures with UNKNOWN layout use this translation.
 * Explicit console layouts require their own layout/backing implementation.
 */
/* Exact observed native-owned, single-sample color attachment profiles.
 * The pinned XG implementation recognizes both high-bit flag families for
 * UNKNOWN-layout color targets (tiled.rs::compute_64k_color).
 * Do not interpret them as Vulkan usage bits or admit CPU aliasing. */
static int retail_native_color_desc(const D3D12_RESOURCE_DESC *d){
    return d&&d->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D&&
        d->Width&&d->Width<=16384&&d->Height&&d->Height<=16384&&
        d->DepthOrArraySize==1&&d->MipLevels==1&&d->SampleDesc.Count==1&&
        !d->SampleDesc.Quality&&d->Layout==D3D12_TEXTURE_LAYOUT_UNKNOWN&&
        (!d->Alignment||d->Alignment==65536)&&
        ((d->Format==DXGI_FORMAT_A8_UNORM&&(UINT)d->Flags==0x00300001u)||
         (d->Format==DXGI_FORMAT_R16G16B16A16_FLOAT&&(UINT)d->Flags==0x00c00001u));
}
/* Measured single-sample, UNKNOWN-layout native color targets. Route
 * addressed creation through the same general image contract as slot 25;
 * never reinterpret the Xbox address as linear pixel backing. */
static int retail_addressed_color_desc(const D3D12_RESOURCE_DESC *d){
    struct wh_native_resource_plan plan=native_resource_plan(d);
    if((plan.profile==WH_RESOURCE_NO_METADATA||plan.profile==WH_RESOURCE_OPAQUE_ATTACHMENT)&&(plan.usage&1u))return 1;
    return d&&d->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D&&
        d->Width&&d->Width<=16384&&d->Height&&d->Height<=16384&&
        d->DepthOrArraySize==1&&d->MipLevels==1&&d->SampleDesc.Count==1&&
        !d->SampleDesc.Quality&&d->Layout==D3D12_TEXTURE_LAYOUT_UNKNOWN&&
        (!d->Alignment||d->Alignment==65536)&&
        d->Format==DXGI_FORMAT_B8G8R8A8_UNORM&&(UINT)d->Flags==0x00300001u;
}
static unsigned texture_host_flags(const D3D12_RESOURCE_DESC *desc){
    unsigned guest=(unsigned)desc->Flags;
    unsigned depth=wh_depth_attachment_flags((unsigned)desc->Format,desc->SampleDesc.Count,guest);
    if(depth!=UINT32_MAX&&desc->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D&&
       desc->Layout==D3D12_TEXTURE_LAYOUT_UNKNOWN)return depth;
    if(retail_native_color_desc(desc))return D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    struct wh_native_resource_plan plan=native_resource_plan(desc);
    if(plan.profile!=WH_RESOURCE_REJECT)return plan.usage;
    if(retail_addressed_color_desc(desc))return guest&0x5u;
    if(desc->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE1D&&texture_line_desc(desc))return guest&D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    /* Reviewed R8 UNKNOWN-layout native-owned texture profile. The native
     * allocation and creation paths both consume this normalized usage. */
    if(guest==0x00300000u&&desc->Format==DXGI_FORMAT_R8_UNORM&&
       desc->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D&&
       desc->Layout==D3D12_TEXTURE_LAYOUT_UNKNOWN)return 0;
    if(retail_small_rgba(desc))return 0;
    if(guest==0x00300005u)return 0x5u;
    return guest;
}
static int texture_flags(const D3D12_RESOURCE_DESC *desc){
    const unsigned supported=D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET|D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS|D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE;
    unsigned native=texture_host_flags(desc);
    if(texture_native_plane(desc))return 1;
    if(retail_addressed_color_desc(desc)&&desc->Format==DXGI_FORMAT_B5G5R5A1_UNORM)return 1;
    if(!retail_legacy_color(desc->Format)&&!retail_small_rgba(desc)&&!texture_float_plane(desc))return 0;
    return !(native&~supported)&&native!=D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE;
}
static void texture_wire(uint8_t *b,const D3D12_RESOURCE_DESC *desc){
    wh_put32(b,(uint32_t)desc->Width);wh_put32(b+4,desc->Height);wh_put32(b+8,(uint32_t)desc->Format);wh_put32(b+12,texture_host_flags(desc));
    if(getenv("WORMHOLE_NATIVE_ALLOCATION_TRACE")&&
       texture_host_flags(desc)!=(unsigned)desc->Flags)
        fprintf(stderr,"V07 TEXTURE_FLAG_TRANSLATION guest=0x%x native=0x%x\n",
            (unsigned)desc->Flags,texture_host_flags(desc));
}
/* Shared by allocation, committed creation and placed creation. Preserve each legacy packet length. */
static UINT native_texture_wire(uint8_t *b,const D3D12_RESOURCE_DESC *desc){
    texture_wire(b,desc);
    if(desc->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE1D){
        wh_put64(b+16,desc->Alignment);wh_put32(b+24,desc->DepthOrArraySize);
        wh_put32(b+28,1);wh_put32(b+32,desc->MipLevels);return 36;
    }
    if(desc->DepthOrArraySize>1){
        wh_put64(b+16,desc->Alignment);wh_put32(b+24,desc->DepthOrArraySize);return 28;
    }
    if(desc->Alignment==4096){wh_put64(b+16,4096);return 24;}
    return 16;
}
static int texture_desc(const D3D12_RESOURCE_DESC *desc){
    if(texture_line_desc(desc))return 1;
    return desc&&desc->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D&&texture_alignment(desc)&&desc->Width&&desc->Width<=16384&&desc->Height&&desc->Height<=16384&&(desc->DepthOrArraySize==1||retail_small_rgba(desc))&&desc->MipLevels==1&&color_texel(desc->Format)&&desc->SampleDesc.Count==1&&!desc->SampleDesc.Quality&&desc->Layout==D3D12_TEXTURE_LAYOUT_UNKNOWN&&texture_flags(desc);
}
/* All native allocation entry points use the same physical extent query.
 * The metadata result is independent of budget admission at create time. */
static HRESULT native_texture_requirements(Device *d,const D3D12_RESOURCE_DESC *desc,uint64_t *bytes,uint64_t *alignment){
    if(!texture_desc(desc))return E_NOTIMPL;
    uint8_t b[36],result[16];
    const UINT packet=native_texture_wire(b,desc);
    HRESULT hr=status(wh_rpc_call(&d->rpc,53,b,packet,result,16));if(FAILED(hr))return hr;
    uint64_t n=wh_get64(result),a=wh_get64(result+8);
    uint64_t minimum=0;
    const unsigned texel=color_texel(desc->Format);
    for(UINT m=0;m<desc->MipLevels;m++){
        uint64_t w=desc->Width>>m,h=(uint64_t)desc->Height>>m;
        minimum+=(w?w:1)*(h?h:1)*texel*desc->DepthOrArraySize;
    }
    const int small=desc->Alignment==4096;
    if(!n||n<minimum||n==UINT64_MAX||!a||(a&(a-1))||
       (small?a!=4096:a<65536)||n%a)return E_FAIL;
    *bytes=n;*alignment=a;return S_OK;
}
/* Native-owned, UNKNOWN-layout, typed color MSAA. The exact sample
 * count reaches VkImage creation; do not lower MSAA to single-sample. */
static int retail_msaa_desc(const D3D12_RESOURCE_DESC *desc){
    return desc&&desc->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D&&desc->Width&&desc->Width<=16384&&desc->Height&&desc->Height<=16384&&
        desc->DepthOrArraySize==1&&desc->MipLevels==1&&retail_legacy_color(desc->Format)&&
        (desc->SampleDesc.Count==2||desc->SampleDesc.Count==4||desc->SampleDesc.Count==8)&&!desc->SampleDesc.Quality&&
        desc->Layout==D3D12_TEXTURE_LAYOUT_UNKNOWN&&(desc->Flags==1||desc->Flags==9)&&
        (!desc->Alignment||desc->Alignment==65536||desc->Alignment==4194304);
}
/* Depth resources preserve the guest's typeless identity and flags.
 * Native usage is canonical depth/stencil; aspect views are handled below.
 * No raw console metadata, depth copies or depth draws are admitted here. */
static DXGI_FORMAT retail_depth_format(DXGI_FORMAT f){
    switch((unsigned)f){case 19:case 20:return (DXGI_FORMAT)20;case 39:case 40:return (DXGI_FORMAT)40;
    case 44:case 45:return (DXGI_FORMAT)45;case 53:case 55:return (DXGI_FORMAT)55;default:return DXGI_FORMAT_UNKNOWN;}
}
static unsigned retail_depth_bytes(DXGI_FORMAT f){
    switch((unsigned)retail_depth_format(f)){case 20:return 8;case 40:case 45:return 4;case 55:return 2;default:return 0;}
}
static int retail_depth_desc(const D3D12_RESOURCE_DESC *d){
    return d&&d->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D&&d->Width&&d->Width<=16384&&d->Height&&d->Height<=16384&&
        d->DepthOrArraySize==1&&d->MipLevels==1&&retail_depth_format(d->Format)!=DXGI_FORMAT_UNKNOWN&&
        (d->SampleDesc.Count==1||d->SampleDesc.Count==2||d->SampleDesc.Count==4||d->SampleDesc.Count==8)&&!d->SampleDesc.Quality&&
        d->Layout==D3D12_TEXTURE_LAYOUT_UNKNOWN&&wh_depth_attachment_flags((unsigned)d->Format,d->SampleDesc.Count,(unsigned)d->Flags)!=UINT32_MAX&&
        (!d->Alignment||d->Alignment==65536||(d->SampleDesc.Count>1&&d->Alignment==4194304));
}
static int retail_attachment_desc(const D3D12_RESOURCE_DESC *d){return retail_native_color_desc(d)||retail_msaa_desc(d)||retail_depth_desc(d);}
static int retail_attachment_state(const D3D12_RESOURCE_DESC *d,D3D12_RESOURCE_STATES state){
    const D3D12_RESOURCE_STATES shader=D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE|D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
    if(state&&!(state&~shader))return !(d->Flags&D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE);
    if(retail_depth_desc(d))return state==D3D12_RESOURCE_STATE_COMMON||state==D3D12_RESOURCE_STATE_DEPTH_WRITE||state==D3D12_RESOURCE_STATE_DEPTH_READ;
    return texture_state_with_resolve(d,state,1)&&state!=D3D12_RESOURCE_STATE_RESOLVE_DEST;
}
static int retail_attachment_clear(const D3D12_RESOURCE_DESC *d,const D3D12_CLEAR_VALUE *clear){
    if(!clear)return 1;
    return clear->Format==(retail_depth_desc(d)?retail_depth_format(d->Format):d->Format);
}
static void retail_msaa_wire(uint8_t b[28],const D3D12_RESOURCE_DESC *desc){
    texture_wire(b,desc);wh_put32(b+16,desc->SampleDesc.Count);wh_put64(b+20,desc->Alignment);
}
static HRESULT retail_msaa_requirements(Device *d,const D3D12_RESOURCE_DESC *desc,uint64_t *size,uint64_t *alignment){
    uint8_t b[28],r[16];retail_msaa_wire(b,desc);
    HRESULT hr=status(wh_rpc_call(&d->rpc,73,b,sizeof(b),r,sizeof(r)));if(FAILED(hr))return hr;
    *size=wh_get64(r);*alignment=wh_get64(r+8);
    uint64_t expected=desc->SampleDesc.Count==1||desc->Alignment==65536?65536:4194304;
    unsigned texel=retail_depth_desc(desc)?retail_depth_bytes(desc->Format):color_texel(desc->Format);
    if(*alignment!=expected||!*size||*size%expected||*size<desc->Width*desc->Height*texel*desc->SampleDesc.Count)return E_FAIL;
    return S_OK;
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
    uint64_t total=0,maximum=0;
    for(UINT i=0;i<count;i++){
        uint64_t reserved,alignment=65536;
        if(shader_buffer_desc(d,&descs[i]))reserved=(descs[i].Width+65535)&~UINT64_C(65535);
        else if(retail_microtile_query_desc(&descs[i])){
            HRESULT hr=retail_microtile_query(d,&descs[i],&reserved,&alignment);
            if(FAILED(hr)){allocation_rejected("microtile_requirements",visible,i,&descs[i],hr);return out;}
        }
        else if(retail_xg_desc(&descs[i])){
            if(FAILED(retail_xg_requirements(d,&descs[i],&reserved,&alignment))){allocation_rejected("xg_requirements",visible,i,&descs[i],0);return out;}
            fprintf(stderr,"V07 RETAIL_XG_ALLOCATION size=%llu alignment=%llu\n",(unsigned long long)reserved,(unsigned long long)alignment);
            fprintf(stderr,"V07 TYPED_ALLOCATION layout=%u format=%u width=%llu height=%u requested=%llu size=%llu alignment=%llu\n",
                (UINT)descs[i].Layout,(unsigned)descs[i].Format,(unsigned long long)descs[i].Width,descs[i].Height,(unsigned long long)descs[i].Alignment,(unsigned long long)reserved,(unsigned long long)alignment);
            if(descs[i].Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE3D)fprintf(stderr,"V07 XG_VOLUME_ALLOCATION format=%u width=%llu height=%u depth=%u requested=%llu size=%llu alignment=%llu\n",(unsigned)descs[i].Format,(unsigned long long)descs[i].Width,descs[i].Height,(unsigned)descs[i].DepthOrArraySize,(unsigned long long)descs[i].Alignment,(unsigned long long)reserved,(unsigned long long)alignment);
            if(descs[i].Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D&&descs[i].Format==DXGI_FORMAT_R8G8B8A8_UNORM)fprintf(stderr,"V07 XG_RGBA_ALLOCATION requested=%llu size=%llu alignment=%llu\n",
                (unsigned long long)descs[i].Alignment,(unsigned long long)reserved,(unsigned long long)alignment);
        }else if(native_mip_plane(&descs[i])){
            HRESULT hr=native_mip_requirements(d,&descs[i],&reserved,&alignment);
            if(FAILED(hr)){allocation_rejected("native_mip_requirements",visible,i,&descs[i],hr);return out;}
        }else if(typed_xg_query_desc(&descs[i])){
            HRESULT hr=typed_xg_query(d,&descs[i],&reserved,&alignment);
            if(FAILED(hr)){allocation_rejected("general_xg_requirements",visible,i,&descs[i],hr);return out;}
        }else if(wh_depth_reference_query_flags((unsigned)descs[i].Format,descs[i].SampleDesc.Count,(unsigned)descs[i].Flags)){
            // Reference queries for these flag combinations return the
            // ordinary depth footprint. Keep raw flags in the caller's
            // descriptor. Internal split backing is NOT guest reservation.
            D3D12_RESOURCE_DESC normalized=descs[i];
            normalized.Flags=D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
            if(!retail_depth_desc(&normalized)){
                allocation_rejected("reference_depth_query_shape",visible,i,&descs[i],0);return out;
            }
            HRESULT hr=retail_msaa_requirements(d,&normalized,&reserved,&alignment);
            if(FAILED(hr)){allocation_rejected("reference_depth_query_requirements",visible,i,&descs[i],hr);return out;}
            fprintf(stderr,"V07 REFERENCE_DEPTH_QUERY format=%u flags=%08x size=%llu alignment=%llu creation_admitted=0\n",
                (unsigned)descs[i].Format,(unsigned)descs[i].Flags,(unsigned long long)reserved,(unsigned long long)alignment);
        }else if(retail_attachment_desc(&descs[i])){
            HRESULT hr=retail_msaa_requirements(d,&descs[i],&reserved,&alignment);
            if(FAILED(hr)){allocation_rejected("msaa_requirements",visible,i,&descs[i],hr);return out;}
            if(retail_native_color_desc(&descs[i]))fprintf(stderr,"V07 NATIVE_COLOR_ALLOCATION format=%u flags=%08x size=%llu alignment=%llu\n",(unsigned)descs[i].Format,(unsigned)descs[i].Flags,(unsigned long long)reserved,(unsigned long long)alignment);
            else if(retail_depth_desc(&descs[i]))fprintf(stderr,"V07 DEPTH_ALLOCATION format=%u samples=%u requested=%llu size=%llu alignment=%llu\n",(unsigned)descs[i].Format,descs[i].SampleDesc.Count,(unsigned long long)descs[i].Alignment,(unsigned long long)reserved,(unsigned long long)alignment);
            else fprintf(stderr,"V07 MSAA_ALLOCATION format=%u samples=%u requested=%llu size=%llu alignment=%llu\n",(unsigned)descs[i].Format,descs[i].SampleDesc.Count,(unsigned long long)descs[i].Alignment,(unsigned long long)reserved,(unsigned long long)alignment);
        }else if(texture_desc(&descs[i])){
            HRESULT hr=native_texture_requirements(d,&descs[i],&reserved,&alignment);
            if(FAILED(hr)){allocation_rejected("native_requirements",visible,i,&descs[i],hr);return out;}
            if(retail_small_rgba(&descs[i])){
                if(descs[i].Format==DXGI_FORMAT_R8G8B8A8_UNORM)fprintf(stderr,"V07 SMALL_RGBA_ALLOCATION requested=%llu size=%llu alignment=%llu\n",
                    (unsigned long long)descs[i].Alignment,(unsigned long long)reserved,(unsigned long long)alignment);
                fprintf(stderr,"V07 TYPED_ALLOCATION layout=0 format=%u width=%llu height=%u requested=%llu size=%llu alignment=%llu\n",
                    (unsigned)descs[i].Format,(unsigned long long)descs[i].Width,descs[i].Height,(unsigned long long)descs[i].Alignment,(unsigned long long)reserved,(unsigned long long)alignment);
            }
        }else{allocation_rejected("unsupported_descriptor",visible,i,&descs[i],0);return out;}
        if(descs[i].Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D&&descs[i].DepthOrArraySize>1)
            fprintf(stderr,"V07 ARRAY_ALLOCATION layout=%u format=%u layers=%u requested=%llu size=%llu alignment=%llu\n",(UINT)descs[i].Layout,(UINT)descs[i].Format,(UINT)descs[i].DepthOrArraySize,(unsigned long long)descs[i].Alignment,(unsigned long long)reserved,(unsigned long long)alignment);
        uint64_t offset;
        if(!wh_resource_append(&total,&maximum,reserved,alignment,&offset)){
            allocation_rejected("alignment_or_overflow",visible,i,&descs[i],0);return out;
        }
    }
    if(!wh_resource_finish(total,maximum,&total)){allocation_rejected("aggregate_overflow",visible,count,NULL,0);return out;}
    *out=(D3D12_RESOURCE_ALLOCATION_INFO){total,maximum};
    if(getenv("WORMHOLE_NATIVE_ALLOCATION_TRACE"))fprintf(stderr,"V07 ALLOCATION_INFO count=%u size=%llu alignment=%llu\n",count,(unsigned long long)total,(unsigned long long)maximum);
    return out;
}
/* Xbox Device8+ allocation-info2 ABI. Use explicit fixed-width layout rather
 * than requiring recent MinGW headers. DESC1 has a 64-byte stride: the feedback
 * region starts at byte 52 (inside the tail padding of DESC). */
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
} RetailResourceDesc1;
typedef struct {UINT64 Offset,Alignment,SizeInBytes;} RetailAllocationInfo1;
_Static_assert(sizeof(RetailResourceDesc1)==64,"DESC1 stride");
_Static_assert(offsetof(RetailResourceDesc1,Alignment)==8 && offsetof(RetailResourceDesc1,Flags)==48 && offsetof(RetailResourceDesc1,FeedbackWidth)==52,"DESC1 offsets");
_Static_assert(sizeof(RetailAllocationInfo1)==24 && offsetof(RetailAllocationInfo1,SizeInBytes)==16,"INFO1 stride");
/* Query one existing allocation contract per DESC1, then publish the whole
 * batch transactionally. No sampler-feedback support is invented. */
static int retail_info2_append(uint64_t *end,uint64_t *maximum,const D3D12_RESOURCE_ALLOCATION_INFO *item,RetailAllocationInfo1 *placement){
    const uint64_t a=item->Alignment,n=item->SizeInBytes;
    uint64_t start;
    if(!a||n%a||!wh_resource_append(end,maximum,n,a,&start))return 0;
    *placement=(RetailAllocationInfo1){start,a,n};
    return 1;
}
static D3D12_RESOURCE_ALLOCATION_INFO * WINAPI retail_allocation_info2(D3D12_RESOURCE_ALLOCATION_INFO *out,Device *d,UINT visible,UINT count,const RetailResourceDesc1 *descs,RetailAllocationInfo1 *details){
    if(!out)return NULL;
    *out=(D3D12_RESOURCE_ALLOCATION_INFO){UINT64_MAX,0};
    if(!d||visible>1||!count||count>256||!descs){
        fprintf(stderr,"V07 INFO2_REJECT reason=arguments visible=%u count=%u\n",visible,count);return out;
    }
    RetailAllocationInfo1 placements[256];uint64_t end=0,maximum=1;
    for(UINT i=0;i<count;i++){
        const RetailResourceDesc1 *s=&descs[i];
        D3D12_RESOURCE_DESC v={.Dimension=s->Dimension,.Alignment=s->Alignment,.Width=s->Width,.Height=s->Height,
            .DepthOrArraySize=s->DepthOrArraySize,.MipLevels=s->MipLevels,.Format=s->Format,.SampleDesc=s->SampleDesc,.Layout=s->Layout,.Flags=s->Flags};
        if(s->FeedbackWidth||s->FeedbackHeight||s->FeedbackDepth){
            allocation_rejected("info2_feedback",visible,i,&v,0);return out;
        }
        D3D12_RESOURCE_ALLOCATION_INFO item;
        allocation_info(&item,d,visible,1,&v);
        if(!retail_info2_append(&end,&maximum,&item,&placements[i])){
            allocation_rejected("info2_item",visible,i,&v,0);return out;
        }
        if(getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS"))fprintf(stderr,"V07 INFO2_ITEM index=%u dim=%u width=%llu height=%u depth=%u mips=%u format=%u layout=%u samples=%u flags=%08x requested=%llu offset=%llu size=%llu alignment=%llu\n",i,(unsigned)v.Dimension,(unsigned long long)v.Width,v.Height,(unsigned)v.DepthOrArraySize,(unsigned)v.MipLevels,(unsigned)v.Format,(unsigned)v.Layout,v.SampleDesc.Count,(unsigned)v.Flags,(unsigned long long)v.Alignment,(unsigned long long)placements[i].Offset,(unsigned long long)placements[i].SizeInBytes,(unsigned long long)placements[i].Alignment);
    }
    uint64_t total;
    if(!wh_resource_finish(end,maximum,&total)){allocation_rejected("info2_aggregate_overflow",visible,count,NULL,0);return out;}
    if(details)memcpy(details,placements,count*sizeof(*details));
    *out=(D3D12_RESOURCE_ALLOCATION_INFO){total,maximum};
    fprintf(stderr,"V07 INFO2_ADMITTED count=%u details=%u size=%llu alignment=%llu\n",count,(unsigned)(details!=NULL),(unsigned long long)total,(unsigned long long)maximum);fflush(stderr);
    return out;
}

/* Observation only: do not normalize or replace a rejected size. */
static D3D12_RESOURCE_ALLOCATION_INFO * WINAPI retail_allocation_trace(D3D12_RESOURCE_ALLOCATION_INFO *out,Device *d,UINT visible,UINT count,const D3D12_RESOURCE_DESC *descs){
    D3D12_RESOURCE_ALLOCATION_INFO *result=allocation_info(out,d,visible,count,descs);
    if(getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS")&&out&&result==out){
        static volatile LONG sequence;
        LONG seq=InterlockedIncrement(&sequence);
        if(seq<=4096||out->SizeInBytes==UINT64_MAX){
            fprintf(stderr,"V07 ALLOC_CONTRACT seq=%ld visible=%u count=%u size=%llu alignment=%llu rejected=%d\n",(long)seq,visible,count,(unsigned long long)out->SizeInBytes,(unsigned long long)out->Alignment,out->SizeInBytes==UINT64_MAX);
            for(UINT i=0;descs&&i<count&&i<16;i++){
                D3D12_RESOURCE_DESC v;SIZE_T read=0;
                if(!ReadProcessMemory(GetCurrentProcess(),descs+i,&v,sizeof(v),&read)||read!=sizeof(v))break;
                fprintf(stderr,"V07 ALLOC_DESC seq=%ld index=%u dim=%u width=%llu height=%u depth=%u mips=%u format=%u samples=%u quality=%u layout=%u flags=%08x alignment=%llu\n",(long)seq,i,(unsigned)v.Dimension,(unsigned long long)v.Width,v.Height,(unsigned)v.DepthOrArraySize,(unsigned)v.MipLevels,(unsigned)v.Format,v.SampleDesc.Count,v.SampleDesc.Quality,(unsigned)v.Layout,(unsigned)v.Flags,(unsigned long long)v.Alignment);
            }
            fflush(stderr);
        }
    }
    return result;
}

/* Reviewed DEVICE slot 38 uses ordinary pointer output arguments. Keep
 * copy metadata independent from optimal tiled allocation requirements. */
static HRESULT WINAPI native_feature_query(Device *d,UINT feature,void *data,UINT size){
    struct wh_feature_request req;
    const int action=wh_feature_prepare(feature,data,size,&req);
    if(action==WH_FEATURE_UNSUPPORTED)return E_NOTIMPL;
    if(action==WH_FEATURE_INVALID)return E_INVALIDARG;
    if(action==WH_FEATURE_LOCAL)return S_OK;
    uint8_t input[8],result[12];
    wh_put32(input,req.format);wh_put32(input+4,req.samples);
    HRESULT hr=status(wh_rpc_call(&d->rpc,126,input,sizeof(input),result,sizeof(result)));
    if(FAILED(hr))return hr;
    uint32_t output[2];
    if(feature==3){
        output[0]=wh_get32(result);output[1]=wh_get32(result+4);
        // Without descriptor heaps, shader-visible access is not exposed.
        if(!d->descriptor_heaps)output[0]&=~(0x100u|0x200u);
    }else output[0]=wh_get32(result+8);
    memcpy((uint8_t*)data+req.output_offset,output,req.output_bytes);
    return S_OK;
}
static void WINAPI native_copyable_footprints(Device *d,const D3D12_RESOURCE_DESC *desc,
    UINT first,UINT count,UINT64 base,D3D12_PLACED_SUBRESOURCE_FOOTPRINT *layouts,
    UINT *rows,UINT64 *row_bytes,UINT64 *total){
    (void)d;
    if(total)*total=UINT64_MAX;
    if(count>WH_FOOTPRINT_MAX_SUBRESOURCES)return;
    struct wh_footprint_plan p;
    uint64_t size;
    const struct wh_footprint_desc q=desc?(struct wh_footprint_desc){
        desc->Width,desc->Alignment,desc->Dimension,desc->Height,desc->DepthOrArraySize,
        desc->MipLevels,desc->Format,desc->SampleDesc.Count,desc->SampleDesc.Quality,desc->Layout
    }:(struct wh_footprint_desc){0};
    if(!wh_fp_plan(&q,&p)||!wh_fp_total(&p,first,count,base,&size)){
        if(layouts)memset(layouts,0xff,(size_t)count*sizeof(*layouts));
        if(rows)memset(rows,0xff,(size_t)count*sizeof(*rows));
        if(row_bytes)memset(row_bytes,0xff,(size_t)count*sizeof(*row_bytes));
        if(getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS"))
            fprintf(stderr,"V07 FOOTPRINT_REJECT dimension=%u format=%u first=%u count=%u\n",q.dimension,q.format,first,count);
        return;
    }
    uint64_t cursor=0;
    for(UINT i=0;i<count;i++){
        struct wh_footprint f;
        if(!wh_fp_next(&p,first+i,base,&cursor,&f))fatal("validated footprint changed");
        if(layouts)layouts[i]=(D3D12_PLACED_SUBRESOURCE_FOOTPRINT){f.offset,{(DXGI_FORMAT)f.format,f.width,f.height,f.depth,f.pitch}};
        if(rows)rows[i]=f.rows;
        if(row_bytes)row_bytes[i]=f.row_bytes;
    }
    if(total)*total=size;
}
static unsigned color_texel(DXGI_FORMAT format){
    unsigned bytes,components;return retail_format_lookup(format,&bytes,&components,0)?bytes:0;
}

/* XG 64 KiB single-mip RGBA8 no-metadata profile: 128x128 texels per tile.
 * The guest extent is independent of the selected Vulkan implementation.
 * Keep the XMem allocation alive but never copy or initialize its texels.
 */
static HRESULT acquire_display_ownership(Resource *r){
    const D3D12_RESOURCE_DESC *desc=&r->desc;
    if(desc->Alignment||desc->Width==0||desc->Width>16384||!desc->Height||desc->Height>16384)
        return E_NOTIMPL;
    SIZE_T bytes=(SIZE_T)((desc->Width+127)/128)*((desc->Height+127)/128)*65536u;
    HMODULE module=NULL;
    if(!GetModuleHandleExW(0,L"xmem.dll",&module))return E_NOTIMPL;
    DescriptorAllocate allocate=(DescriptorAllocate)(Slot)GetProcAddress(module,"XMemAlloc");
    DescriptorFree free_guest=(DescriptorFree)(Slot)GetProcAddress(module,"XMemFree");
    if(!allocate||!free_guest){FreeLibrary(module);return E_NOTIMPL;}
    void *memory=allocate(bytes,WH_DISPLAY_ATTRIBUTES);
    if(!memory){FreeLibrary(module);return E_OUTOFMEMORY;}
    if((uintptr_t)memory>UINTPTR_MAX-bytes){free_guest(memory,WH_DISPLAY_ATTRIBUTES);FreeLibrary(module);return E_INVALIDARG;}
    r->display_module=module;r->display_memory=memory;r->display_bytes=bytes;r->display_free=free_guest;
    trace_display_memory(r,"create");
    return S_OK;
}
static HRESULT WINAPI create_resource(Device *d,const D3D12_HEAP_PROPERTIES *heap,D3D12_HEAP_FLAGS flags,
    const D3D12_RESOURCE_DESC *desc,D3D12_RESOURCE_STATES state,const D3D12_CLEAR_VALUE *clear,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12Resource,out);if(FAILED(hr))return hr;
    if(!heap||!desc)return E_INVALIDARG;
    if(native_mip_plane(desc)){
        if(flags||clear||heap->Type!=D3D12_HEAP_TYPE_DEFAULT||heap->CPUPageProperty!=D3D12_CPU_PAGE_PROPERTY_UNKNOWN||
           heap->MemoryPoolPreference!=D3D12_MEMORY_POOL_UNKNOWN||heap->CreationNodeMask>1||heap->VisibleNodeMask>1||
           !texture_state_with_resolve(desc,state,0))return E_NOTIMPL;
        Resource *r=calloc(1,sizeof(*r));if(!r)return E_OUTOFMEMORY;
        uint8_t b[36],result[8];typed_xg_wire(b,desc);
        hr=status(wh_rpc_call(&d->rpc,99,b,sizeof(b),result,8));if(FAILED(hr)){free(r);return hr;}
        init_obj(&r->obj,res_vt,RES,d);r->id=wh_get64(result);r->desc=*desc;r->heap=*heap;r->state=state;*out=r;
        return S_OK;
    }
    if(typed_mip_plane(desc)){
        if(flags||clear||heap->Type!=D3D12_HEAP_TYPE_DEFAULT||heap->CPUPageProperty!=D3D12_CPU_PAGE_PROPERTY_UNKNOWN||
           heap->MemoryPoolPreference!=D3D12_MEMORY_POOL_UNKNOWN||heap->CreationNodeMask>1||heap->VisibleNodeMask>1||
           !texture_state_with_resolve(desc,state,0))return E_NOTIMPL;
        Resource *r=calloc(1,sizeof(*r));if(!r)return E_OUTOFMEMORY;
        uint8_t b[36],result[8];typed_xg_wire(b,desc);
        hr=status(wh_rpc_call(&d->rpc,94,b,sizeof(b),result,8));if(FAILED(hr)){free(r);return hr;}
        init_obj(&r->obj,res_vt,RES,d);r->id=wh_get64(result);r->desc=*desc;r->heap=*heap;r->state=state;*out=r;
        fprintf(stderr,"G03 MIP_PLANE_COMMITTED format=%u layers=%u mips=%u\n",(UINT)desc->Format,desc->DepthOrArraySize,desc->MipLevels);return S_OK;
    }
    if(retail_xg_desc(desc)){
        // Committed native-owned texture: no guest pointer or aliased tile
        // bytes are exposed. Transfers use the normal linear footprint API.
        uint64_t size,align;
        if(flags||clear||heap->Type!=D3D12_HEAP_TYPE_DEFAULT||heap->CPUPageProperty!=D3D12_CPU_PAGE_PROPERTY_UNKNOWN||
           heap->MemoryPoolPreference!=D3D12_MEMORY_POOL_UNKNOWN||heap->CreationNodeMask>1||heap->VisibleNodeMask>1||!texture_state_with_resolve(desc,state,0))return E_NOTIMPL;
        hr=retail_xg_requirements(d,desc,&size,&align);if(FAILED(hr))return hr;
        Resource *r=calloc(1,sizeof(*r));if(!r)return E_OUTOFMEMORY;
        uint8_t result[8];
        hr=retail_xg_create_native(d,desc,result);if(FAILED(hr)){free(r);return hr;}
        init_obj(&r->obj,res_vt,RES,d);r->id=wh_get64(result);r->desc=*desc;r->heap=*heap;r->state=state;*out=r;
        fprintf(stderr,"V07 RETAIL_XG_COMMITTED bytes=%llu alignment=%llu\n",(unsigned long long)size,(unsigned long long)align);return S_OK;
    }
    if(retail_attachment_desc(desc)){
        if(flags||heap->Type!=D3D12_HEAP_TYPE_DEFAULT||heap->CPUPageProperty!=D3D12_CPU_PAGE_PROPERTY_UNKNOWN||
           heap->MemoryPoolPreference!=D3D12_MEMORY_POOL_UNKNOWN||heap->CreationNodeMask>1||heap->VisibleNodeMask>1||
           !retail_attachment_state(desc,state)||!retail_attachment_clear(desc,clear))return E_NOTIMPL;
        Resource *r=calloc(1,sizeof(*r));if(!r)return E_OUTOFMEMORY;
        uint8_t b[28],result[8];retail_msaa_wire(b,desc);
        hr=status(wh_rpc_call(&d->rpc,74,b,sizeof(b),result,8));if(FAILED(hr)){free(r);return hr;}
        init_obj(&r->obj,res_vt,RES,d);r->id=wh_get64(result);r->desc=*desc;r->heap=*heap;r->state=state;*out=r;return S_OK;
    }
    if(desc->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D||desc->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE1D){
        int target=(desc->Flags&D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET)!=0;
        if(clear&&(!target||clear->Format!=desc->Format))return E_INVALIDARG;
        /* Native display images are presented through the Vulkan
         * swapchain transfer path, not direct console scanout.
         * Optimized clear values remain hints, not initial writes. */
        int display=flags==D3D12_HEAP_FLAG_ALLOW_DISPLAY&&
            target&&desc->Format==DXGI_FORMAT_R8G8B8A8_UNORM&&
            (unsigned)desc->Flags==0x00300005u;
        if((flags!=D3D12_HEAP_FLAG_NONE&&!display)||heap->Type!=D3D12_HEAP_TYPE_DEFAULT||
           heap->CPUPageProperty!=D3D12_CPU_PAGE_PROPERTY_UNKNOWN||heap->MemoryPoolPreference!=D3D12_MEMORY_POOL_UNKNOWN||
           heap->CreationNodeMask>1||heap->VisibleNodeMask>1||!texture_desc(desc)||
           (!texture_state_with_resolve(desc,state,target)&&
            !(state==D3D12_RESOURCE_STATE_UNORDERED_ACCESS&&
              (desc->Flags&D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS))))return E_NOTIMPL;
        Resource *r=calloc(1,sizeof(*r));if(!r)return E_OUTOFMEMORY;
        uint8_t b[36],result[8];UINT packet=native_texture_wire(b,desc);
        hr=status(wh_rpc_call(&d->rpc,20,b,packet,result,8));if(FAILED(hr)){free(r);return hr;}
        init_obj(&r->obj,res_vt,RES,d);r->id=wh_get64(result);r->desc=*desc;r->heap=*heap;r->state=state;
        if(display){hr=acquire_display_ownership(r);if(FAILED(hr)){release(&r->obj);return hr;}}
        *out=r;
        if(display&&getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS"))
            fprintf(stderr,"V07 DISPLAY_TEXTURE_CREATE width=%llu height=%u clear_hint=%d\n",
                (unsigned long long)desc->Width,desc->Height,clear!=NULL);
        return S_OK;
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
    /* Direct upload buffers are native-owned and now participate in the
     * input VA index. Reserve before creating the host allocation, and
     * leave existing non-IA and readback address semantics unchanged. */
    int input_va=d->input_assembly&&heap->Type==D3D12_HEAP_TYPE_UPLOAD;
    uint64_t va_bytes=(desc->Width+65535)&~UINT64_C(65535);
    if(input_va&&(!vm_range_fits(d->next_va,va_bytes)||!wh_va_reserve(&d->va_index)))return E_OUTOFMEMORY;
    Resource *r=calloc(1,sizeof(*r));if(!r)return E_OUTOFMEMORY;
    uint8_t b[8],result[8];wh_put64(b,desc->Width);
    hr=status(wh_rpc_call(&d->rpc,10,b,8,result,8));if(FAILED(hr)){free(r);return hr;}
    init_obj(&r->obj,res_vt,RES,d);r->id=wh_get64(result);r->desc=*desc;r->heap=*heap;r->state=state;r->pageable=d->residency_enabled;r->residency=1;
    if(input_va){r->va=d->next_va;d->next_va+=va_bytes;if(!wh_va_append(&d->va_index,r->va,r->desc.Width,r))fatal("input VA index publication failed");}
    *out=r;return S_OK;
}
static uint64_t WINAPI gpu_address(Resource *r){if(r->retail_addressed||r->xg_addressed||r->attachment_addressed)return r->guest_va;if(!r->va)fatal("GPU VA unavailable for resource profile");return r->va;}
static HRESULT retail_address_map(Resource *r,UINT sub,const D3D12_RANGE *read,void **out);
static void retail_address_unmap(Resource *r,UINT sub,const D3D12_RANGE *written);
static HRESULT WINAPI map(Resource *r,UINT sub,const D3D12_RANGE *read,void **out){
    if(!out)return E_POINTER;
    *out=NULL;
    if(r->retail_addressed)return retail_address_map(r,sub,read,out);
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
    if(r->retail_addressed){retail_address_unmap(r,sub,written);return;}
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
/* Xbox device slot 26 uses a leading hidden result pointer. */
static D3D12_HEAP_PROPERTIES * WINAPI custom_heap_properties(
    D3D12_HEAP_PROPERTIES *out, Device *device, UINT node, D3D12_HEAP_TYPE type)
{
    if (!out) return NULL;
    if (node > 1) fatal("unsupported heap node");
    D3D12_HEAP_PROPERTIES props = {
        .Type = D3D12_HEAP_TYPE_CUSTOM,
        .CreationNodeMask = 1,
        .VisibleNodeMask = 1,
        .MemoryPoolPreference = D3D12_MEMORY_POOL_L0
    };
    switch (type) {
    case D3D12_HEAP_TYPE_DEFAULT:
        props.CPUPageProperty = D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE;
        props.MemoryPoolPreference = D3D12_MEMORY_POOL_L1;
        break;
    case D3D12_HEAP_TYPE_UPLOAD:
        props.CPUPageProperty = D3D12_CPU_PAGE_PROPERTY_WRITE_COMBINE;
        break;
    case D3D12_HEAP_TYPE_READBACK:
        props.CPUPageProperty = D3D12_CPU_PAGE_PROPERTY_WRITE_BACK;
        break;
    default:
        fatal("unsupported custom heap query");
    }
    if (wh_rpc_call(&device->rpc, 5, NULL, 0, NULL, 0))
        fatal("discrete heap topology unavailable");
    *out = props;
    return out;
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
/* Slot 9 registers an opaque allocation callback/context. This provider
 * owns translated command storage; never invoke an unqualified callback.
 * Reject guest packet storage instead of silently losing commands. */
static void WINAPI register_allocator_callback(Allocator *a,uintptr_t callback,uintptr_t context){
    if(!a||a->obj.vt!=alloc_vt||a->obj.kind!=ALLOC||!a->obj.parent||
       a->obj.parent->obj.vt!=retail_device_vt||
       !wh_allocator_callback_set(&a->command_memory,callback,context,
           a->recording||InterlockedCompareExchange(&a->deferred,0,0))){
        report_missing_caller("Allocator",9,__builtin_return_address(0));
        fatal("unsupported allocator callback registration");
    }
    static volatile LONG reports;
    if(InterlockedIncrement(&reports)<=32)
        fprintf(stderr,"V07 ALLOCATOR_CALLBACK_REGISTERED type=%u storage=native\n",(unsigned)a->type);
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
    int lazy_sparse=d->sparse_textures&&desc->Flags==D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES&&desc->Alignment!=4194304;
    int image_heap=lazy_sparse||(d->texture_heaps&&(desc->Flags==D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES||desc->Flags==D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES));
    if((desc->Alignment&&desc->Alignment!=65536&&!(image_heap&&desc->Alignment==4194304&&desc->SizeInBytes%4194304==0))||(!image_heap&&desc->Flags!=D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS)||
       p->Type!=D3D12_HEAP_TYPE_DEFAULT||p->CPUPageProperty!=D3D12_CPU_PAGE_PROPERTY_UNKNOWN||
       p->MemoryPoolPreference!=D3D12_MEMORY_POOL_UNKNOWN||p->CreationNodeMask>1||p->VisibleNodeMask>1)return E_NOTIMPL;
    MemoryHeap *h=calloc(1,sizeof(*h));if(!h)return E_OUTOFMEMORY;
    uint8_t b[16],result[8];wh_put64(b,desc->SizeInBytes);
    h->image_heap=image_heap;h->tile_pool=d->sparse_guest&&!image_heap;
    if(lazy_sparse){memset(result,0,sizeof(result));hr=S_OK;}
    else if(h->image_heap)hr=status(wh_rpc_call(&d->rpc,54,b,8,result,8));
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
static HRESULT materialize_placed_image_heap(Device *d,MemoryHeap *h){
    AcquireSRWLockExclusive(&h->materialize_lock);
    HRESULT hr=S_OK;
    if(h->sparse_id)hr=E_NOTIMPL;
    else if(!h->id){
        if(!d->texture_heaps)hr=E_NOTIMPL;
        else{
            uint8_t b[8],result[8];wh_put64(b,h->desc.SizeInBytes);
            hr=status(wh_rpc_call(&d->rpc,54,b,8,result,8));
            if(SUCCEEDED(hr)){h->id=wh_get64(result);if(!h->id)hr=E_FAIL;}
        }
    }
    ReleaseSRWLockExclusive(&h->materialize_lock);return hr;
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
    if(h->image_heap&&native_mip_plane(desc)){
        uint64_t size,align;
        if(h->desc.Flags!=D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES||clear||!texture_state_with_resolve(desc,state,0))return E_INVALIDARG;
        hr=native_mip_requirements(d,desc,&size,&align);if(FAILED(hr))return hr;
        if(offset%align||offset>h->desc.SizeInBytes||size>h->desc.SizeInBytes-offset)return E_INVALIDARG;
        Resource *r=calloc(1,sizeof(*r));if(!r)return E_OUTOFMEMORY;
        hr=materialize_placed_image_heap(d,h);if(FAILED(hr)){free(r);return hr;}
        uint8_t b[52],result[8];wh_put64(b,h->id);wh_put64(b+8,offset);typed_xg_wire(b+16,desc);
        hr=status(wh_rpc_call(&d->rpc,99,b,sizeof(b),result,8));if(FAILED(hr)){free(r);return hr;}
        init_obj(&r->obj,res_vt,RES,d);r->id=wh_get64(result);r->desc=*desc;r->heap=h->desc.Properties;r->state=state;*out=r;return S_OK;
    }
    if(h->image_heap&&retail_attachment_desc(desc)){
        uint64_t size,align;
        if(h->desc.Flags!=D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES||!retail_attachment_state(desc,state)||!retail_attachment_clear(desc,clear))return E_NOTIMPL;
        hr=retail_msaa_requirements(d,desc,&size,&align);if(FAILED(hr))return hr;
        if(offset%align||offset>h->desc.SizeInBytes||size>h->desc.SizeInBytes-offset||
           (align==4194304&&h->desc.Alignment!=4194304))return E_INVALIDARG;
        Resource *r=calloc(1,sizeof(*r));if(!r)return E_OUTOFMEMORY;
        hr=materialize_placed_image_heap(d,h);if(FAILED(hr)){free(r);return hr;}
        uint8_t b[44],result[8];wh_put64(b,h->id);wh_put64(b+8,offset);retail_msaa_wire(b+16,desc);
        hr=status(wh_rpc_call(&d->rpc,74,b,sizeof(b),result,8));if(FAILED(hr)){free(r);return hr;}
        init_obj(&r->obj,res_vt,RES,d);r->id=wh_get64(result);r->desc=*desc;r->heap=h->desc.Properties;r->state=state;*out=r;return S_OK;
    }
    if(h->image_heap){
        if(!texture_desc(desc))return E_NOTIMPL;
        int target=(desc->Flags&D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET)!=0;
        if(target!=(h->desc.Flags==D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES)|| (clear&&(!target||clear->Format!=desc->Format)))return E_INVALIDARG;
        if(!texture_state_with_resolve(desc,state,target))return E_NOTIMPL;
        uint64_t size,align;
        hr=native_texture_requirements(d,desc,&size,&align);if(FAILED(hr))return hr;
        if(offset%align||offset>h->desc.SizeInBytes||size>h->desc.SizeInBytes-offset)return E_INVALIDARG;
        Resource *r=calloc(1,sizeof(*r));if(!r)return E_OUTOFMEMORY;
        hr=materialize_placed_image_heap(d,h);if(FAILED(hr)){free(r);return hr;}
        uint8_t b[52],result[8];wh_put64(b,h->id);wh_put64(b+8,offset);
        UINT packet=native_texture_wire(b+16,desc);
        hr=status(wh_rpc_call(&d->rpc,56,b,16+packet,result,8));if(FAILED(hr)){free(r);return hr;}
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
static int sparse_texture_state(D3D12_RESOURCE_STATES state){
    const UINT shader=D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE|D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
    return texture_state(state,0)||(state&&!(state&~shader));
}
static HRESULT create_reserved_texture(Device *d,const D3D12_RESOURCE_DESC *desc,D3D12_RESOURCE_STATES state,const D3D12_CLEAR_VALUE *clear,void **out){
    UINT block,element,tw,th;
    if(!d->sparse_textures||clear||desc->Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE2D||
       !desc->Width||desc->Width>16384||!desc->Height||desc->Height>16384||!desc->DepthOrArraySize||
       !desc->MipLevels||desc->MipLevels>15||desc->SampleDesc.Count!=1||desc->SampleDesc.Quality||
       (desc->Alignment&&desc->Alignment!=WH_ST_PAGE)||desc->Layout!=D3D12_TEXTURE_LAYOUT_64KB_UNDEFINED_SWIZZLE||
       desc->Flags||!sparse_texture_state(state)||!wh_st_format(desc->Format,&block,&element,&tw,&th))return E_NOTIMPL;
    Resource *r=calloc(1,sizeof(*r));if(!r)return E_OUTOFMEMORY;
    r->sparse_texture=calloc(1,sizeof(*r->sparse_texture));
    if(!r->sparse_texture){free(r);return E_OUTOFMEMORY;}
    uint8_t b[28],reply[104];wh_put32(b,1);wh_put32(b+4,1);
    wh_put32(b+8,(UINT)desc->Width);wh_put32(b+12,desc->Height);wh_put32(b+16,desc->DepthOrArraySize);
    wh_put32(b+20,desc->MipLevels);wh_put32(b+24,desc->Format);
    HRESULT hr=status(wh_rpc_call(&d->rpc,129,b,sizeof(b),reply,8));
    if(FAILED(hr))goto fail;
    r->id=wh_get64(reply);if(!r->id){hr=E_FAIL;goto fail;}
    wh_put32(b+4,2);wh_put64(b+8,r->id);
    hr=status(wh_rpc_call(&d->rpc,129,b,16,reply,sizeof(reply)));if(FAILED(hr))goto fail;
    uint64_t g[13];for(unsigned i=0;i<13;i++)g[i]=wh_get64(reply+8*i);
    if(g[0]!=desc->Width||g[1]!=desc->Height||g[2]!=desc->DepthOrArraySize||g[3]!=desc->MipLevels||
       !wh_st_layout(r->sparse_texture,desc->Format,g)){hr=E_NOTIMPL;goto fail;}
    r->tile_refs=calloc(r->sparse_texture->total,sizeof(*r->tile_refs));if(!r->tile_refs){hr=E_OUTOFMEMORY;goto fail;}
    init_obj(&r->obj,res_vt,RES,d);r->desc=*desc;r->state=state;r->reserved=1;r->heap.Type=D3D12_HEAP_TYPE_DEFAULT;*out=r;
    fprintf(stderr,"V07 RESERVED_TEXTURE_CREATED tiles=%u standard=%u packed=%u layers=%u\n",r->sparse_texture->total,r->sparse_texture->standard,r->sparse_texture->tail_tiles,r->sparse_texture->layers);
    return S_OK;
fail:
    if(r->id&&sparse_texture_rpc(d,5,r->id))fatal("reserved texture rollback failed");
    free(r->tile_refs);free(r->sparse_texture);free(r);return hr;
}
/* Explicit opt-in transfer-only reserved buffers. No native GPU VA or
 * shader binding is exposed. In this profile explicit heaps are tile pools,
 * not general placed-resource heaps. */
static HRESULT WINAPI create_reserved(Device *d,const D3D12_RESOURCE_DESC *desc,D3D12_RESOURCE_STATES state,const D3D12_CLEAR_VALUE *clear,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12Resource,out);if(FAILED(hr))return hr;
    if(!desc)return E_INVALIDARG;
    if(desc->Dimension!=D3D12_RESOURCE_DIMENSION_BUFFER)return create_reserved_texture(d,desc,state,clear,out);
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
    if(!child(r?&r->obj:NULL,d,RES)||!r->reserved||(count&&*count&&!tilings))fatal("unsupported reserved tiling query");
    if(r->sparse_texture){
        WhSparseTextureLayout *l=r->sparse_texture;
        if(tiles)*tiles=l->total;
        if(packed){memset(packed,0,sizeof(*packed));packed->NumStandardMips=(UINT8)l->standard;
            packed->NumPackedMips=(UINT8)(l->mips-l->standard);packed->NumTilesForPackedMips=l->tail_tiles;
            packed->StartTileIndexInOverallResource=l->tail_tiles?l->standard_tiles:0;}
        if(shape)*shape=(D3D12_TILE_SHAPE){l->tw,l->th,1};
        if(count){UINT total=l->layers*l->mips;if(first>total)fatal("invalid sparse tiling subresource");
            UINT n=*count;if(n>total-first)n=total-first;*count=n;
            for(UINT i=0;i<n;i++){UINT sub=first+i,m=sub%l->mips,layer=sub/l->mips;
                tilings[i]=m<l->standard?(D3D12_SUBRESOURCE_TILING){l->nx[m],(UINT16)l->ny[m],1,layer*l->per_layer+l->start[m]}:
                    (D3D12_SUBRESOURCE_TILING){0,0,0,UINT32_MAX};
            }}
        return;
    }
    if(!d->sparse_guest||first!=0)fatal("unsupported reserved buffer tiling query");
    UINT n=(UINT)(r->desc.Width/WH_PAGE);
    if(tiles)*tiles=n;
    if(packed){memset(packed,0,sizeof(*packed));packed->NumStandardMips=1;packed->StartTileIndexInOverallResource=n;}
    if(shape)*shape=(D3D12_TILE_SHAPE){65536,1,1};
    if(count&&*count){*count=1;*tilings=(D3D12_SUBRESOURCE_TILING){n,1,1,0};}
}
/* Texture-only heaps choose one native backing class on first use.
 * Tile indices and offsets are normalized, never raw Xbox addresses. */
static void update_texture_tiles(Queue *q,Resource *r,UINT regions,const D3D12_TILED_RESOURCE_COORDINATE *coord,const D3D12_TILE_REGION_SIZE *size,MemoryHeap *h,UINT ranges,const D3D12_TILE_RANGE_FLAGS *range_flags,const UINT *offsets,const UINT *counts,D3D12_TILE_MAPPING_FLAGS flags){
    Device *d=q->obj.parent;const WhSparseTextureLayout *l=r->sparse_texture;
    if(!d->sparse_textures||!regions||regions>WH_ST_LIMIT||!ranges||ranges>WH_ST_LIMIT||
       flags!=D3D12_TILE_MAPPING_FLAG_NONE||(h&&(!child(&h->obj,d,MEMHEAP)||!h->image_heap||h->desc.Flags!=D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES)))
        fatal("unsupported reserved texture mapping");
    UINT tiles[WH_ST_LIMIT],used=0;uint8_t seen[WH_ST_LIMIT]={0};
    for(UINT j=0;j<regions;j++){
        D3D12_TILED_RESOURCE_COORDINATE c=coord?coord[j]:(D3D12_TILED_RESOURCE_COORDINATE){0};
        D3D12_TILE_REGION_SIZE region=size?size[j]:(D3D12_TILE_REGION_SIZE){l->total,FALSE,0,0,0};
        UINT first;
        if(!wh_st_index(l,c.Subresource,c.X,c.Y,c.Z,&first)||!region.NumTiles||region.NumTiles>l->total-used)fatal("invalid sparse texture region");
        if(region.UseBox){
            UINT mip=c.Subresource%l->mips;
            if(mip>=l->standard||region.Depth!=1||!region.Width||!region.Height||
               region.Width>l->nx[mip]-c.X||region.Height>l->ny[mip]-c.Y||
               (uint64_t)region.Width*region.Height!=region.NumTiles)fatal("invalid sparse texture box");
            for(UINT y=0;y<region.Height;y++)for(UINT x=0;x<region.Width;x++){
                UINT k=first+y*l->nx[mip]+x;if(seen[k]++)fatal("duplicate sparse tile");tiles[used++]=k;}
        }else{
            if(region.NumTiles>l->total-first)fatal("sparse linear range overflow");
            for(UINT k=first;k<first+region.NumTiles;k++){if(seen[k]++)fatal("duplicate sparse tile");tiles[used++]=k;}
        }
    }
    MemoryHeap *next[WH_ST_LIMIT];uint64_t physical[WH_ST_LIMIT]={0};uint8_t changes[WH_ST_LIMIT]={0};
    for(UINT k=0;k<l->total;k++)next[k]=r->tile_refs[k];
    UINT pos=0;int need_heap=0;
    for(UINT j=0;j<ranges;j++){
        UINT n=counts?counts[j]:used-pos;
        D3D12_TILE_RANGE_FLAGS f=range_flags?range_flags[j]:D3D12_TILE_RANGE_FLAG_NONE;
        if(!n||n>used-pos||(f!=D3D12_TILE_RANGE_FLAG_NONE&&f!=D3D12_TILE_RANGE_FLAG_NULL&&f!=D3D12_TILE_RANGE_FLAG_SKIP))fatal("unsupported sparse range");
        if(f==D3D12_TILE_RANGE_FLAG_NONE&&(!h||!offsets||offsets[j]>=h->desc.SizeInBytes/WH_ST_PAGE||n>h->desc.SizeInBytes/WH_ST_PAGE-offsets[j]))fatal("sparse physical range overflow");
        for(UINT i=0;i<n;i++){
            UINT k=tiles[pos+i];if(f==D3D12_TILE_RANGE_FLAG_SKIP)continue;
            changes[k]=1;next[k]=f==D3D12_TILE_RANGE_FLAG_NULL?NULL:h;
            if(next[k]){physical[k]=(uint64_t)(offsets[j]+i)*WH_ST_PAGE;need_heap=1;}
        }
        pos+=n;
    }
    if(pos!=used)fatal("sparse range coverage mismatch");
    /* An opaque tail is bound as a complete contiguous allocation, not
     * independent swizzled tile fragments. Preflight before materializing. */
    for(UINT k=0;k<l->total;k++)if(changes[k]){
        WhSparseTextureTile t;if(!wh_st_tile(l,k,&t))fatal("sparse tile projection");
        if(t.tail){
            UINT first=k-t.x;
            for(UINT i=0;i<t.span;i++)if(!changes[first+i]||next[first+i]!=next[first]||
                (next[first]&&physical[first+i]!=physical[first]+(uint64_t)i*WH_ST_PAGE))fatal("partial or noncontiguous packed mip mapping");
        }
    }
    if(h)AcquireSRWLockExclusive(&h->materialize_lock);
    if(h&&h->id)fatal("placed texture heap cannot be used for sparse tiles");
    if(need_heap&&!h->sparse_id){
        uint8_t b[24],out[8];wh_put32(b,1);wh_put32(b+4,6);wh_put64(b+8,r->id);wh_put64(b+16,h->desc.SizeInBytes);
        if(wh_rpc_call(&d->rpc,129,b,sizeof(b),out,8))fatal("sparse image heap allocation failed");
        h->sparse_id=wh_get64(out);if(!h->sparse_id)fatal("invalid sparse image heap id");
    }
    if(h)ReleaseSRWLockExclusive(&h->materialize_lock);
    uint8_t *packet=calloc(1,8+(size_t)l->total*48);if(!packet)fatal("sparse mapping allocation");
    wh_put32(packet,1);wh_put32(packet+4,9);UINT records=0;
    for(UINT k=0;k<l->total;k++)if(changes[k]){
        WhSparseTextureTile t;if(!wh_st_tile(l,k,&t))fatal("sparse tile projection");
        if(t.tail&&t.x)continue;
        if(!next[k]&&!r->tile_refs[k])continue;
        uint8_t *b=packet+8+48*records++;
        wh_put64(b,r->id);wh_put64(b+8,next[k]?next[k]->sparse_id:0);wh_put64(b+16,physical[k]);
        wh_put32(b+24,t.tail);wh_put32(b+28,t.tail?0:t.mip);wh_put32(b+32,t.layer);
        wh_put32(b+36,t.tail?0:t.x);wh_put32(b+40,t.y);
    }
    uint8_t ticket[8];if(records&&wh_rpc_call(&d->rpc,129,packet,8+48*records,ticket,8))fatal("native reserved texture map failed");
    free(packet);
    for(UINT k=0;k<l->total;k++)if(next[k]&&next[k]!=r->tile_refs[k])addref(&next[k]->obj);
    for(UINT k=0;k<l->total;k++){MemoryHeap *old=r->tile_refs[k];r->tile_refs[k]=next[k];if(old&&old!=next[k])release(&old->obj);}
}
static void update_tiles_now(Queue *q,Resource *r,UINT regions,const D3D12_TILED_RESOURCE_COORDINATE *coord,const D3D12_TILE_REGION_SIZE *size,MemoryHeap *h,UINT ranges,const D3D12_TILE_RANGE_FLAGS *range_flags,const UINT *offsets,const UINT *counts,D3D12_TILE_MAPPING_FLAGS flags){
    Device *d=q->obj.parent;
    if(child(r?&r->obj:NULL,d,RES)&&r->sparse_texture){update_texture_tiles(q,r,regions,coord,size,h,ranges,range_flags,offsets,counts,flags);return;}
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
    HRESULT setup=ensure_xmem_subscription(d);if(FAILED(setup))return setup;
    WhBacking probe={0};WhMapping guard={0};
    HRESULT hr=wh_mapping_attach(&guard,base,bytes);if(FAILED(hr))return hr;
    hr=wh_access_acquire(base,bytes,&probe);
    wh_backing_release(&probe);int live=wh_mapping_live(&guard);wh_mapping_detach(&guard);
    if(FAILED(hr)||!live)return FAILED(hr)?hr:E_FAIL;
    uint64_t token=++d->next_pool;
    d->pools[free_slot]=(PagePool){base,bytes,token};*out=(SIZE_T)token;return S_OK;
}
/* Retail page registration is interval metadata, not a physical allocation.
 * Reviewed reference: TuxBox 11a278a device/heap.rs validate_shared_range.
 * Never acquire an entire large arena. Resource creation/access still uses
 * the existing XMem mapping watch and bounded slice acquisition. */
static HRESULT retail_pool_validate(uint64_t base,UINT count,const char **reason){
    /* CPU registration is not a GPU virtual address allocation. The
     * advertised GPU window applies to GPU VAs, not CPU-backed pools.
     * Preserve overflow, alignment and complete VirtualQuery checks. */
    uint64_t bytes=(uint64_t)count*WH_PAGE;
    if(!base){*reason="zero-base";return E_INVALIDARG;}
    if(base%WH_PAGE){*reason="alignment";return E_INVALIDARG;}
    if(!count){*reason="zero-count";return E_INVALIDARG;}
    if(bytes>UINT64_MAX-base){*reason="overflow";return E_INVALIDARG;}

    uint64_t end=base+bytes,cursor=base;
    while(cursor<end){
        MEMORY_BASIC_INFORMATION m={0};
        if(VirtualQuery((const void *)(uintptr_t)cursor,&m,sizeof(m))!=sizeof(m)){
            *reason="virtual-query";return E_INVALIDARG;
        }
        uint64_t start=(uint64_t)(uintptr_t)m.BaseAddress,size=(uint64_t)m.RegionSize;
        if(m.State!=MEM_COMMIT||m.Protect!=PAGE_READWRITE){*reason="not-committed-readwrite";return E_INVALIDARG;}
        if(start>cursor||!size||size>UINT64_MAX-start||start+size<=cursor){*reason="region-overflow";return E_INVALIDARG;}
        cursor=start+size;
    }
    *reason="ok";return S_OK;
}
static HRESULT retail_register_interval(Device *d,uint64_t base,UINT count,SIZE_T *out,const char **reason){
    *reason="output";if(!out)return E_POINTER;*out=0;
    HRESULT hr=retail_pool_validate(base,count,reason);if(FAILED(hr))return hr;
    uint64_t bytes=(uint64_t)count*WH_PAGE;
    unsigned slot=64;
    for(unsigned i=0;i<64;i++){
        PagePool *p=&d->pools[i];
        if(!p->token){if(slot==64)slot=i;continue;}
        if(base<p->base+p->bytes&&p->base<base+bytes){*reason="overlap";return E_INVALIDARG;}
    }
    if(slot==64||d->next_pool==UINT64_MAX){*reason="pool-capacity";return E_OUTOFMEMORY;}
    /* Keep the same callback subscription as the legacy path. Registering
     * a pool does not authorize later access to missing or stale backing. */
    hr=ensure_xmem_subscription(d);if(FAILED(hr)){*reason="xmem-subscription";return hr;}
    uint64_t token=++d->next_pool;
    d->pools[slot]=(PagePool){base,bytes,token};*out=(SIZE_T)token;
    *reason="ok";return S_OK;
}
static HRESULT WINAPI retail_register_pages(Device *d,uint64_t base,UINT count,SIZE_T *out){
    const int gpu_window_match=vm_range_fits(base,(uint64_t)count*WH_PAGE);
    const char *reason;HRESULT hr=retail_register_interval(d,base,count,out,&reason);
    static volatile LONG logged;
    if(getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS")&&InterlockedIncrement(&logged)<=128){
        fprintf(stderr,"V07 PAGE_POOL_REGISTER pages=%u bytes=%llu hr=%08lx reason=%s gpu_window_match=%d deferred=1 token=%llu\n",
          count,(unsigned long long)((uint64_t)count*WH_PAGE),(unsigned long)hr,reason,gpu_window_match,
          (unsigned long long)(SUCCEEDED(hr)&&out?*out:0));fflush(stderr);
    }
    return hr;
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
/* CPU-visible and physical XMem ranges can share an Xbox VA space. The
 * resource retains the guest address. Acquire the current translations at
 * point of use; never send a Wine process address over the Vulkan RPC. */
static int writable_run(uint64_t address,uint64_t bytes);
static HRESULT project_retail(Resource *r,uint64_t offset,uint64_t bytes,WhBacking *lease,
                              WhBackingRun *runs,uint32_t *count){
    uint64_t extent=r->xg_addressed?r->xg_bytes:r->desc.Width;
    if(!bytes||offset>extent||bytes>extent-offset||extent>UINT64_MAX-r->guest_va)return E_INVALIDARG;
    uint64_t address=r->guest_va+offset, base=address&~(WH_PAGE-1);
    if(bytes>UINT64_MAX-(address-base)-(WH_PAGE-1))return E_INVALIDARG;
    uint64_t pages=((address-base+bytes+WH_PAGE-1)&~(WH_PAGE-1));
    if(GetModuleHandleW(L"xmem.dll")){
        if(pages>WH_PAGE*WH_MAX_RUNS)return E_NOTIMPL;
        HRESULT hr=wh_access_acquire(base,pages,lease);
        if(SUCCEEDED(hr)){
            hr=wh_backing_project(lease,address,bytes,runs,count);
            if(FAILED(hr))wh_backing_release(lease);
            return hr;
        }
        /* Only the XMem "unowned range" result permits ordinary Wine pages. */
        if(hr!=HRESULT_FROM_WIN32(ERROR_NOT_FOUND))return hr;
    }
    if(!writable_run(address,bytes))return E_ACCESSDENIED;
    runs[0]=(WhBackingRun){address,bytes};*count=1;return S_OK;
}
static HRESULT retail_address_map(Resource *r,UINT sub,const D3D12_RANGE *read,void **out){
    if(sub||r->mapped||(read&&(read->Begin>read->End||read->End>r->desc.Width)))return E_INVALIDARG;
    WhBackingRun run;
    uint32_t count=1;
    HRESULT hr=project_retail(r,0,r->desc.Width,r->backing,&run,&count);
    if(FAILED(hr))return hr;
    if(!writable_run(run.address,run.bytes)){wh_backing_release(r->backing);return E_ACCESSDENIED;}
    *out=r->mapped=(uint8_t *)(uintptr_t)run.address;return S_OK;
}
typedef void (WINAPI *NoteWrite)(uint64_t,uint64_t);
static void retail_address_unmap(Resource *r,UINT sub,const D3D12_RANGE *written){
    SIZE_T begin=written?written->Begin:0,end=written?written->End:r->desc.Width;
    if(sub||!r->mapped||begin>end||end>r->desc.Width)fatal("invalid placed buffer Unmap");
    if(end>begin&&r->backing->module){
        NoteWrite note=(NoteWrite)(Slot)GetProcAddress(r->backing->module,"TuxBoxNotePhysicalWrite");
        if(!note)fatal("missing XMem write tracking");
        note(r->guest_va+begin,end-begin);
    }
    r->mapped=NULL;wh_backing_release(r->backing);
}
// The caller owns a local lease only in the short-access profile. The
// legacy path borrows its resource-lifetime backing, never releases it here.
static HRESULT project_virtual(Resource *r,uint64_t offset,uint64_t bytes,WhBacking *lease,WhBackingRun *runs,uint32_t *count){
    if(!r->backing||!range(r,offset,bytes)||!backing_live(r)||r->virtual_dword.module)return E_INVALIDARG;
    if(r->retail_addressed)return project_retail(r,offset,bytes,lease,runs,count);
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
/* Caller-supplied staging allows dependency sequences to reserve all
 * guest-side transfer scratch before their first visible side effect. */
static HRESULT upload_virtual_into(Resource *r,uint64_t offset,uint64_t bytes,uint8_t *data,size_t capacity){
    if(!data||!bytes||bytes>capacity||bytes>16u*1024u*1024u)return E_INVALIDARG;
    WhBacking lease={0};WhBackingRun runs[WH_MAX_RUNS];uint32_t count=WH_MAX_RUNS;
    HRESULT hr=project_virtual(r,offset,bytes,&lease,runs,&count);if(FAILED(hr))return hr;
    size_t pos=0;
    for(uint32_t i=0;i<count;i++){
        SIZE_T read=0;
        if(!runs[i].bytes||runs[i].bytes>bytes-pos||
           !ReadProcessMemory(GetCurrentProcess(),(const void *)(uintptr_t)runs[i].address,data+pos,(SIZE_T)runs[i].bytes,&read)||read!=runs[i].bytes){hr=E_FAIL;break;}
        pos+=(size_t)read;
    }
    wh_backing_release(&lease);
    if(FAILED(hr)||pos!=bytes||!backing_live(r))return E_FAIL;
    hr=status(wh_rpc_upload(&r->obj.parent->rpc,r->id,offset,data,pos));
    return backing_live(r)?hr:E_FAIL;
}
static HRESULT upload_virtual(Resource *r,uint64_t offset,uint64_t bytes){
    if(!bytes||bytes>16u*1024u*1024u)return E_INVALIDARG;
    uint8_t *data=malloc((size_t)bytes);if(!data)return E_OUTOFMEMORY;
    HRESULT hr=upload_virtual_into(r,offset,bytes,data,(size_t)bytes);
    free(data);return hr;
}
/* Copy-only staged writeback. The XMem hold protects the acquired backing
 * allocation, not the current guest mapping. The caller must externally
 * synchronize guest CPU accesses and remapping across this submission.
 * No writable shader VA, persistent Vulkan alias or zero-copy claim. */
static int accessible_run(uint64_t address,uint64_t bytes,int write){
    if(!address||!bytes||bytes>UINT64_MAX-address)return 0;
    uint64_t end=address+bytes;
    while(address<end){
        MEMORY_BASIC_INFORMATION m;
        if(!VirtualQuery((const void *)(uintptr_t)address,&m,sizeof(m))||m.State!=MEM_COMMIT||
           (m.Protect&(PAGE_GUARD|PAGE_NOACCESS)))return 0;
        DWORD protection=m.Protect&0xff;
        if(protection!=PAGE_READWRITE&&protection!=PAGE_EXECUTE_READWRITE&&
           (write||(protection!=PAGE_READONLY&&protection!=PAGE_WRITECOPY&&
                    protection!=PAGE_EXECUTE_READ&&protection!=PAGE_EXECUTE_WRITECOPY)))return 0;
        uint64_t base=(uint64_t)(uintptr_t)m.BaseAddress;
        if(base>address||m.RegionSize>UINT64_MAX-base||base+m.RegionSize<=address)return 0;
        address=base+m.RegionSize;
    }
    return 1;
}
static int writable_run(uint64_t address,uint64_t bytes){return accessible_run(address,bytes,1);}
static HRESULT writable_projection(Resource *r,uint64_t offset,uint64_t bytes,WhBacking *lease,WhBackingRun *runs,uint32_t *count){
    if(!r->retail_addressed&&r->state!=D3D12_RESOURCE_STATE_COPY_DEST)return E_INVALIDARG;
    HRESULT hr=project_virtual(r,offset,bytes,lease,runs,count);
    if(FAILED(hr))return hr;
    if((!r->retail_addressed||lease->module)&&r->obj.parent->xmem_access&&!GetProcAddress(lease->module,"TuxBoxNotePhysicalWrite")){wh_backing_release(lease);return E_NOTIMPL;}
    for(uint32_t i=0;i<*count;i++)if(!writable_run(runs[i].address,runs[i].bytes)){wh_backing_release(lease);return E_ACCESSDENIED;}
    if(!backing_live(r)){wh_backing_release(lease);return E_FAIL;}
    return S_OK;
}
static HRESULT download_virtual_into(Resource *r,uint64_t offset,uint64_t bytes,uint8_t *data,size_t capacity){
    if(!data||!bytes||bytes>capacity||bytes>16u*1024u*1024u)return E_INVALIDARG;
    // Read GPU staging into local memory before acquiring the CPU lease.
    uint8_t packet[20];wh_put64(packet,r->id);wh_put64(packet+8,offset);wh_put32(packet+16,(uint32_t)bytes);
    HRESULT hr=status(wh_rpc_call(&r->obj.parent->rpc,12,packet,sizeof(packet),data,(size_t)bytes));
    if(FAILED(hr)||!backing_live(r))return FAILED(hr)?hr:E_FAIL;
    if(r->virtual_dword.module){
        if(bytes!=4||offset%4)return E_INVALIDARG;
        /* Publish the actual retired GPU result, not the recorded input.
         * The allocator retains ownership and serializes the byte write. */
        return wh_virtual_dword_publish(&r->virtual_dword,offset,wh_get32(data));
    }
    WhBacking lease={0};WhBackingRun runs[WH_MAX_RUNS];uint32_t count=WH_MAX_RUNS;
    hr=writable_projection(r,offset,bytes,&lease,runs,&count);if(FAILED(hr))return hr;
    NoteWrite note=lease.module?(NoteWrite)(Slot)GetProcAddress(lease.module,"TuxBoxNotePhysicalWrite"):NULL;
    size_t pos=0;
    for(uint32_t i=0;i<count;i++){
        SIZE_T written=0;
        if(!backing_live(r)||!runs[i].bytes||runs[i].bytes>bytes-pos){hr=E_FAIL;break;}
        BOOL ok=WriteProcessMemory(GetCurrentProcess(),(void *)(uintptr_t)runs[i].address,data+pos,(SIZE_T)runs[i].bytes,&written);
        if(written>runs[i].bytes){hr=E_FAIL;break;}
        // Publish the guest virtual interval, including reported partial writes.
        if(note&&written)note(r->guest_va+offset+pos,written);
        if(!ok||written!=runs[i].bytes){hr=E_FAIL;break;}
        pos+=(size_t)written;
    }
    wh_backing_release(&lease);
    return SUCCEEDED(hr)&&pos==bytes&&backing_live(r)?S_OK:E_FAIL;
}
static HRESULT download_virtual(Resource *r,uint64_t offset,uint64_t bytes){
    if(!bytes||bytes>16u*1024u*1024u)return E_INVALIDARG;
    uint8_t *data=malloc((size_t)bytes);if(!data)return E_OUTOFMEMORY;
    HRESULT hr=download_virtual_into(r,offset,bytes,data,(size_t)bytes);
    free(data);return hr;
}
/* One explicit synthetic RTS0 profile: one pixel-visible root constant
 * parameter, b0 space0, four DWORDs. Never infer arbitrary SGPR packing. */
static HRESULT create_root_impl(Device *d,UINT node,const void *data,SIZE_T n,const GUID *iid,void **out,int retail){
    HRESULT hr=check_output(iid,&IID_ID3D12RootSignature,out);if(FAILED(hr))return wh_xdxr_trace_hr(__func__,__LINE__,hr);
    static const uint32_t header[]={1,92,1,36,0x30535452,48};
    static const uint32_t body[]={1,1,24,0,48,0,1,5,36,0,0,4};
    static const uint32_t cs_header[]={1,88,1,36,0x30535452,44};
    static const uint32_t cs_body[]={1,1,24,0,44,0,4,0,36,0,0};
    const uint8_t *b=data;
    if(node>1||!b||n<32||n>1048576||memcmp(b,"DXBC",4))return wh_xdxr_trace_hr(__func__,__LINE__,E_NOTIMPL);
    int graphics=n==92&&!memcmp(b+20,header,sizeof(header))&&!memcmp(b+44,body,sizeof(body));
    int legacy=n==88&&!memcmp(b+20,cs_header,sizeof(cs_header))&&!memcmp(b+44,cs_body,sizeof(cs_body));
    int inline_abi=!graphics&&d->inline_roots;
    int typed_profile=d->compute_enabled&&getenv("WORMHOLE_NATIVE_RETAIL_COMPUTE")&&(retail||d->descriptor_heaps);
    int retain=!graphics&&(retail||typed_profile)&&(inline_abi||!legacy);
    if(!graphics&&!retain&&(!d->compute_enabled||(!legacy&&!inline_abi)))return wh_xdxr_trace_hr(__func__,__LINE__,E_NOTIMPL);
    Root *r=calloc(1,sizeof(*r)+n);if(!r)return wh_xdxr_trace_hr(__func__,__LINE__,E_OUTOFMEMORY);
    if(inline_abi||retain){
        uint8_t result[128];hr=status(wh_rpc_call(&d->rpc,retain?63:41,b,n,result,sizeof(result)));
        if(FAILED(hr)){free(r);return wh_xdxr_trace_hr(__func__,__LINE__,hr);}
        for(unsigned i=0;i<32;i++)r->layout[i]=wh_get32(result+4*i);
        if(retain&&!r->layout[0]&&!r->layout[1]){
            for(unsigned i=2;i<32;i++)if(r->layout[i]){free(r);return wh_xdxr_trace_hr(__func__,__LINE__,E_FAIL);}
            r->metadata_only=1;inline_abi=0;
            if(getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS"))InterlockedExchange(&wh_xdxr_trace_active,1);
        }else{
            if(!r->layout[0]||r->layout[0]>27||r->layout[1]<5||r->layout[1]>31){free(r);return wh_xdxr_trace_hr(__func__,__LINE__,E_FAIL);}
            inline_abi=1;
            if(!d->compute_enabled){r->metadata_only=1;inline_abi=0;}
        }
        if(retain&&getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS"))
            fprintf(stderr,"V07 ROOT_OBJECT bytes=%llu metadata_only=%d inline=%d\n",(unsigned long long)n,r->metadata_only,inline_abi);
    }
    init_obj(&r->obj,root_vt,ROOT,d);memcpy(r->bytes,b,n);r->len=n;r->compute=!graphics;r->inline_abi=inline_abi;*out=r;return wh_xdxr_trace_hr(__func__,__LINE__,S_OK);
}
static HRESULT WINAPI create_root(Device *d,UINT node,const void *data,SIZE_T n,const GUID *iid,void **out){
    return create_root_impl(d,node,data,n,iid,out,d->obj.vt==retail_device_vt);
}
/* Opt-in private raster input capture. No execution authorization, no raw
 * shader contents in logs, and no effect on the existing HRESULT path. */
static int wh_raster_capture_blob(const char *dir,const char *name,const void *ptr,SIZE_T n){
    if(!ptr||!n||n>3*1048576+4096)return 0;
    char path[2048];int count=snprintf(path,sizeof(path),"%s\\%s",dir,name);
    if(count<0||(size_t)count>=sizeof(path))return 0;
    uint8_t *bytes=malloc(n);if(!bytes)return 0;
    SIZE_T got=0;int ok=0;
    if(ReadProcessMemory(GetCurrentProcess(),ptr,bytes,n,&got)&&got==n){
        HANDLE f=CreateFileA(path,GENERIC_WRITE,0,NULL,CREATE_NEW,FILE_ATTRIBUTE_NORMAL,NULL);
        if(f!=INVALID_HANDLE_VALUE){DWORD written=0;ok=WriteFile(f,bytes,(DWORD)n,&written,NULL)&&written==n;CloseHandle(f);if(!ok)DeleteFileA(path);}
    }
    free(bytes);return ok;
}
static void wh_capture_raster(const Root *r,const D3D12_GRAPHICS_PIPELINE_STATE_DESC *p,const char *phase,
    char *captured,size_t capacity){
    char base[1024],dir[1200],state[1024];
    DWORD n=GetEnvironmentVariableA("WORMHOLE_NATIVE_RASTER_CAPTURE_DIR",base,sizeof(base));
    if(n<3||n>=sizeof(base)||base[1]!=':'||(base[2]!='\\'&&base[2]!='/'))return;
    DWORD attr=GetFileAttributesA(base);if(attr==INVALID_FILE_ATTRIBUTES||!(attr&FILE_ATTRIBUTE_DIRECTORY)||(attr&FILE_ATTRIBUTE_REPARSE_POINT))return;
    if(!r->len||r->len>1048576||!p->VS.BytecodeLength||p->VS.BytecodeLength>1048576||!p->PS.BytecodeLength||p->PS.BytecodeLength>1048576)return;
    // Reserve a separate bounded capture budget for the previously
    // rejected named-input / inactive-depth family.
    static volatile LONG sequence,inactive_depth_sequence;
    const int inactive_depth=p->InputLayout.NumElements&&p->DSVFormat!=DXGI_FORMAT_UNKNOWN&&
        !p->DepthStencilState.DepthEnable&&!p->DepthStencilState.StencilEnable;
    LONG seq=InterlockedIncrement(inactive_depth?&inactive_depth_sequence:&sequence);
    if(seq<1||seq>128)return;
    if(inactive_depth)seq+=128;
    int len=snprintf(dir,sizeof(dir),"%s\\pso-%lu-%ld",base,(unsigned long)GetCurrentProcessId(),(long)seq);
    if(len<0||(size_t)len>=sizeof(dir)||!CreateDirectoryA(dir,NULL))return;
    if(!wh_raster_capture_blob(dir,"root.dxbc",r->bytes,r->len)||!wh_raster_capture_blob(dir,"vs.dxbc",p->VS.pShaderBytecode,p->VS.BytecodeLength)||!wh_raster_capture_blob(dir,"ps.dxbc",p->PS.pShaderBytecode,p->PS.BytecodeLength))return;
    len=snprintf(state,sizeof(state),"{\"phase\":\"%s\",\"targets\":%u,\"rtv0\":%u,\"dsv\":%u,\"input_count\":%u,\"sample_count\":%u,\"sample_quality\":%u,\"sample_mask\":%u,\"topology\":%u,\"fill\":%u,\"cull\":%u,\"depth\":%u,\"stencil\":%u,\"blend\":%u,\"write_mask\":%u,\"root_metadata_only\":%u}\n",
        phase,(unsigned)p->NumRenderTargets,(unsigned)p->RTVFormats[0],(unsigned)p->DSVFormat,(unsigned)p->InputLayout.NumElements,(unsigned)p->SampleDesc.Count,(unsigned)p->SampleDesc.Quality,(unsigned)p->SampleMask,(unsigned)p->PrimitiveTopologyType,(unsigned)p->RasterizerState.FillMode,(unsigned)p->RasterizerState.CullMode,(unsigned)!!p->DepthStencilState.DepthEnable,(unsigned)!!p->DepthStencilState.StencilEnable,(unsigned)!!p->BlendState.RenderTarget[0].BlendEnable,(unsigned)p->BlendState.RenderTarget[0].RenderTargetWriteMask,(unsigned)!!r->metadata_only);
    if(len>0&&(size_t)len<sizeof(state)&&wh_raster_capture_blob(dir,"state.json",state,(SIZE_T)len)){
        fprintf(stderr,"V07 PRIVATE_RASTER_CAPTURE complete seq=%ld\n",(long)seq);
        if(captured&&strlen(dir)<capacity)memcpy(captured,dir,strlen(dir)+1);
    }
}
/* Select by the implemented binding ABI, not a title hash. The Rust host
 * independently validates the complete root and exact translated program.
 * This classifier authorizes routing only, never shader execution. */
static int wh_raster_root_recording_profile(const Root *r,unsigned kinds[32],unsigned visibility_out[32],
    unsigned extents[32],unsigned heap_types[32],int bindless){
    if(bindless&&(!getenv("WORMHOLE_NATIVE_GRAPHICS_BINDLESS_RECORDING")||!r||!r->metadata_only||
        !r->obj.parent->input_assembly))return -1;
    if((!getenv("WORMHOLE_NATIVE_RETAIL_PSO")&&!getenv("WORMHOLE_NATIVE_RETAIL_PSO_LIBRARY")&&!getenv("WORMHOLE_NATIVE_GRAPHICS_JIT_SCRIPT"))||
        !r||r->len<36||r->len>1048576||memcmp(r->bytes,"DXBC",4))return -1;
    const uint8_t *b=r->bytes,*root=NULL;size_t n=r->len,bytes=0;
    if(wh_get32(b+20)!=1||wh_get32(b+24)!=n)return -1;
    UINT count=wh_get32(b+28);
    if(!count||count>4096||count>(n-32)/4)return -1;
    for(UINT i=0;i<count;i++){
        size_t off=wh_get32(b+32+4*i);
        if(off<32+4*count||off>n-8)return -1;
        size_t size=wh_get32(b+off+4);
        if(size>n-off-8)return -1;
        if(!memcmp(b+off,"RTS0",4)){
            if(root)return -1;
            root=b+off+8;bytes=size;
        }
    }
    if(!root||bytes<24)return -1;
    UINT version=wh_get32(root),p=wh_get32(root+8),params=wh_get32(root+4);
    const UINT root_flags=wh_get32(root+20);
    /* IA permission, stage deny flags and descriptor volatility have explicit
       semantics. Stream output, local roots and directly indexed heaps remain gated. */
    int tables=r->obj.parent->input_assembly;
    UINT samplers=wh_get32(root+12),sampler_at=wh_get32(root+16);
    if((version!=1&&version!=2)||params>32||(!tables&&samplers)||samplers>32||
        (samplers&&(sampler_at<24||sampler_at%4||sampler_at>bytes||samplers>(bytes-sampler_at)/52))||(root_flags&~(bindless?0xb3fu:0x33fu))||
        p<24||p%4||p>bytes||params>(bytes-p)/12)return -1;
    UINT stride=version==2?12:8,total=0;
    for(UINT i=0;i<params;i++){
        const uint8_t *header=root+p+12*i;
        UINT kind=wh_get32(header),visibility=wh_get32(header+4),at=wh_get32(header+8);
        if((visibility!=0&&visibility!=1&&visibility!=5)||at<24||at%4||at>bytes)return -1;
        UINT extent=0,heap_type=UINT32_MAX;
        if(kind==0&&tables){
            if(bytes-at<8)return -1;
            UINT ranges=wh_get32(root+at),range_at=wh_get32(root+at+4),range_stride=version==2?24:20;
            if(!ranges||ranges>128||range_at<24||range_at%4||range_at>bytes||ranges>(bytes-range_at)/range_stride)return -1;
            int sampler_table=wh_get32(root+range_at)==3;
            heap_type=sampler_table?D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER:D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
            for(UINT j=0;j<ranges;j++){
                const uint8_t *range=root+range_at+j*range_stride;UINT type=wh_get32(range);
                if((type!=0&&type!=1&&type!=2&&type!=3)||(type==3)!=sampler_table||!wh_get32(range+4)||wh_get32(range+8)>=1024||wh_get32(range+12)>=32||
                   (version==2&&(wh_get32(range+16)&~1u)))return -1;
            }
        }else if(kind==1&&(bindless||tables)){
            if(bytes-at<12||wh_get32(root+at)>=1024||wh_get32(root+at+4)>=32)return -1;
            extent=wh_get32(root+at+8);
            if(!extent||extent>64-total)return -1;
            total+=extent;
        }else if((kind!=2&&kind!=3&&(kind!=4||!tables))||bytes-at<stride||wh_get32(root+at)>=1024||wh_get32(root+at+4)>=32||
            (version==2&&wh_get32(root+at+8)))return -1;
        UINT effective=visibility;
        if(!visibility){
            if((root_flags&0x22u)==0x22u)return -1;
            if(root_flags&2u)effective=5;
            if(root_flags&0x20u)effective=1;
        }else if((visibility==1&&(root_flags&2u))||(visibility==5&&(root_flags&0x20u)))return -1;
        if(kinds)kinds[i]=kind;
        if(visibility_out)visibility_out[i]=effective;
        if(extents)extents[i]=extent;
        if(heap_types)heap_types[i]=heap_type;
    }
    return (int)params;
}
/* The ordinary executable profile is unchanged. The extended profile is
   recording-only; it must never be used to approve a PSO or draw. */
static int wh_retail_raster_root_profile(const Root *r,unsigned kinds[32],unsigned visibility_out[32]){
    return wh_raster_root_recording_profile(r,kinds,visibility_out,NULL,NULL,0);
}
static unsigned wh_retail_raster_roots(const Root *r,unsigned kinds[32],unsigned visibility_out[32]){
    int count=wh_retail_raster_root_profile(r,kinds,visibility_out);
    return count<0?0u:(unsigned)count;
}
static int wh_retail_raster_candidate(const Root *r){return wh_retail_raster_root_profile(r,NULL,NULL)>=0;}
static int wh_raster_color_format(DXGI_FORMAT format){
    unsigned bytes,components;return retail_format_lookup(format,&bytes,&components,4)!=0||wh_integer_class((unsigned)format)!=WH_CLEAR_NONE;
}
/* D3D input-layout metadata has no binding stride. Keep the semantic
 * declarations owned by the pipeline and specialize against recorded views.
 * The zero-stride template is never substituted for a bound draw. */
static int input_enabled(const Device *d){return d->input_assembly;}
static int capture_input_layout(const D3D12_INPUT_LAYOUT_DESC *desc,WhInputLayout *out){
    if(!desc||!out||!desc->NumElements||desc->NumElements>32||!desc->pInputElementDescs)return 0;
    for(UINT i=0;i<desc->NumElements;i++){
        D3D12_INPUT_ELEMENT_DESC x;SIZE_T got=0;
        if(!ReadProcessMemory(GetCurrentProcess(),desc->pInputElementDescs+i,&x,sizeof(x),&got)||got!=sizeof(x)||!x.SemanticName)return 0;
        WhInputElement e={.index=x.SemanticIndex,.slot=x.InputSlot,.offset=x.AlignedByteOffset,.format=(uint32_t)x.Format,
            .rate=(uint32_t)x.InputSlotClass,.step=x.InstanceDataStepRate};
        unsigned n=0;
        for(;n<sizeof(e.name);n++){
            if(!ReadProcessMemory(GetCurrentProcess(),x.SemanticName+n,&e.name[n],1,&got)||got!=1)return 0;
            if(!e.name[n])break;
        }
        if(n==sizeof(e.name)||!wh_ia_add_element(out,&e))return 0;
    }
    return 1;
}
static HRESULT WINAPI create_graphics_pipeline(Device *d,const D3D12_GRAPHICS_PIPELINE_STATE_DESC *p,UINT extensions,const void *ext,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12PipelineState,out);if(FAILED(hr))return wh_xdxr_trace_hr(__func__,__LINE__,hr);
    if(!p||extensions||ext)return wh_xdxr_trace_hr(__func__,__LINE__,E_NOTIMPL);
    Root *r=(Root *)p->pRootSignature;
    char captured[1200]={0};
    if(child(r?&r->obj:NULL,d,ROOT))wh_capture_raster(r,p,"graphics_constructor",captured,sizeof(captured));
    int retail_raster=child(r?&r->obj:NULL,d,ROOT)&&wh_retail_raster_candidate(r);
    /* Evidence capture has its own 128-request budget. Never make that
       budget a prerequisite for the explicitly enabled observation path.
       Every observation PSO still requires an independent host raw plan. */
    const char *observe_env=getenv("WORMHOLE_NATIVE_GRAPHICS_RAW_OBSERVE");
    const char *record_env=getenv("WORMHOLE_NATIVE_GRAPHICS_BINDLESS_RECORDING");
    int raw_observe=observe_env&&!strcmp(observe_env,"1")&&record_env&&!strcmp(record_env,"1");
    int eligible=!retail_raster&&child(r?&r->obj:NULL,d,ROOT)&&record_env&&
        wh_raster_root_recording_profile(r,NULL,NULL,NULL,NULL,1)>=0;
    int capture_only=wh_graphics_capture_route(retail_raster,eligible,captured[0]!=0,raw_observe);
    if(captured[0]){
        char route[256];
        int len=snprintf(route,sizeof(route),"{\"ordinary\":%u,\"capture_only\":%u,\"bindless_recording\":%u,\"input_assembly\":%u,\"metadata_only\":%u}\n",
            (unsigned)!!retail_raster,(unsigned)!!capture_only,(unsigned)(getenv("WORMHOLE_NATIVE_GRAPHICS_BINDLESS_RECORDING")!=NULL),
            (unsigned)!!input_enabled(d),(unsigned)!!r->metadata_only);
        if(len>0&&(size_t)len<sizeof(route))wh_raster_capture_blob(captured,"route.json",route,(SIZE_T)len);
        fprintf(stderr,"V07 PRIVATE_RASTER_ROUTE ordinary=%u capture_only=%u input_assembly=%u\n",
            (unsigned)!!retail_raster,(unsigned)!!capture_only,(unsigned)!!input_enabled(d));
    }
    if(capture_only)retail_raster=1;
    if(!child(r?&r->obj:NULL,d,ROOT)||(!retail_raster&&(r->metadata_only||r->compute))||!p->VS.pShaderBytecode||!p->PS.pShaderBytecode||
       !p->VS.BytecodeLength||!p->PS.BytecodeLength||p->VS.BytecodeLength>1048576||p->PS.BytecodeLength>1048576)return wh_xdxr_trace_hr(__func__,__LINE__,E_INVALIDARG);
    const D3D12_RENDER_TARGET_BLEND_DESC *blend=&p->BlendState.RenderTarget[0];
    const D3D12_DEPTH_STENCIL_DESC *ds=&p->DepthStencilState;
    int active_depth=ds->DepthEnable||ds->StencilEnable;
    int mrt=p->NumRenderTargets>1;
    int profile=wh_graphics_normalized_profile(retail_raster,input_enabled(d),active_depth,
        p->DSVFormat,p->InputLayout.NumElements,mrt,capture_only);
    if(mrt&&(!profile||p->NumRenderTargets>8))return E_NOTIMPL;
    if((p->DSVFormat!=DXGI_FORMAT_UNKNOWN&&retail_depth_format(p->DSVFormat)!=p->DSVFormat)||
       (active_depth&&(!profile||p->DSVFormat==DXGI_FORMAT_UNKNOWN)))return E_NOTIMPL;
    const UINT native_dsv=wh_graphics_native_dsv(p->DSVFormat,active_depth,profile);
    if(p->DS.BytecodeLength||p->HS.BytecodeLength||p->GS.BytecodeLength||p->StreamOutput.NumEntries||
       p->StreamOutput.NumStrides||(p->InputLayout.NumElements&&!profile)||p->IBStripCutValue||p->Flags||p->CachedPSO.CachedBlobSizeInBytes||
       p->NodeMask>1||!p->NumRenderTargets||p->NumRenderTargets>8||
       (retail_raster?(!wh_raster_color_format(p->RTVFormats[0])||(native_dsv!=0&&native_dsv!=20&&!active_depth)):
          (!retail_legacy_color(p->RTVFormats[0])||p->DSVFormat!=DXGI_FORMAT_UNKNOWN))||
       p->PrimitiveTopologyType!=D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE||p->SampleDesc.Quality||
       (profile?(p->SampleDesc.Count!=1&&p->SampleDesc.Count!=2&&p->SampleDesc.Count!=4&&p->SampleDesc.Count!=8):
           (p->SampleDesc.Count!=1||p->SampleMask!=UINT32_MAX))||
       (!profile&&p->BlendState.AlphaToCoverageEnable)||(!mrt&&p->BlendState.IndependentBlendEnable)||
       blend->LogicOpEnable||(blend->RenderTargetWriteMask&~15u)||
       (blend->BlendEnable&&wh_integer_class((unsigned)p->RTVFormats[0])!=WH_CLEAR_NONE)||
       (!retail_raster&&(blend->BlendEnable||blend->RenderTargetWriteMask!=15))||
       (!profile&&(p->RasterizerState.FillMode!=D3D12_FILL_MODE_SOLID||
       p->RasterizerState.CullMode!=D3D12_CULL_MODE_NONE||p->RasterizerState.DepthBias||
       p->RasterizerState.DepthBiasClamp||p->RasterizerState.SlopeScaledDepthBias||p->RasterizerState.MultisampleEnable))||
       (!retail_raster&&!p->RasterizerState.DepthClipEnable)||
       // Without a native depth attachment, format-dependent depth bias
       // has not been qualified; do not silently change shader Z.
       (profile&&!active_depth&&p->DSVFormat!=DXGI_FORMAT_UNKNOWN&&
        (p->RasterizerState.DepthBias||p->RasterizerState.DepthBiasClamp||p->RasterizerState.SlopeScaledDepthBias))||
       p->RasterizerState.AntialiasedLineEnable||p->RasterizerState.ForcedSampleCount||
       p->RasterizerState.ConservativeRaster){
        if(retail_raster)fprintf(stderr,"V07 RETAIL_RUNTIME_STATE_REJECT color=%u dsv=%u depth_clip=%u\n",(unsigned)p->RTVFormats[0],(unsigned)p->DSVFormat,(unsigned)!!p->RasterizerState.DepthClipEnable);
        if(retail_raster)fprintf(stderr,"V07 RETAIL_STATE_DETAIL ds=%u hs=%u gs=%u stream=%u strides=%u input=%u strip=%u flags=%u cache=%u node=%u targets=%u topology=%u samples=%u quality=%u mask=%u atoc=%u independent=%u blend=%u logic=%u write=%u depth=%u stencil=%u fill=%u cull=%u clip=%u bias=%u clamp=%u slope=%u ms=%u aa=%u forced=%u conservative=%u\n",
            (unsigned)!!p->DS.BytecodeLength,(unsigned)!!p->HS.BytecodeLength,(unsigned)!!p->GS.BytecodeLength,(unsigned)p->StreamOutput.NumEntries,(unsigned)p->StreamOutput.NumStrides,(unsigned)p->InputLayout.NumElements,(unsigned)p->IBStripCutValue,(unsigned)p->Flags,(unsigned)!!p->CachedPSO.CachedBlobSizeInBytes,(unsigned)p->NodeMask,(unsigned)p->NumRenderTargets,(unsigned)p->PrimitiveTopologyType,(unsigned)p->SampleDesc.Count,(unsigned)p->SampleDesc.Quality,(unsigned)p->SampleMask,(unsigned)!!p->BlendState.AlphaToCoverageEnable,(unsigned)!!p->BlendState.IndependentBlendEnable,(unsigned)!!p->BlendState.RenderTarget[0].BlendEnable,(unsigned)!!p->BlendState.RenderTarget[0].LogicOpEnable,(unsigned)p->BlendState.RenderTarget[0].RenderTargetWriteMask,(unsigned)!!p->DepthStencilState.DepthEnable,(unsigned)!!p->DepthStencilState.StencilEnable,(unsigned)p->RasterizerState.FillMode,(unsigned)p->RasterizerState.CullMode,(unsigned)!!p->RasterizerState.DepthClipEnable,(unsigned)!!p->RasterizerState.DepthBias,(unsigned)!!p->RasterizerState.DepthBiasClamp,(unsigned)!!p->RasterizerState.SlopeScaledDepthBias,(unsigned)!!p->RasterizerState.MultisampleEnable,(unsigned)!!p->RasterizerState.AntialiasedLineEnable,(unsigned)p->RasterizerState.ForcedSampleCount,(unsigned)p->RasterizerState.ConservativeRaster);
        return wh_xdxr_trace_hr(__func__,__LINE__,E_NOTIMPL);
    }
    uint8_t extra_wire[7*36]={0};size_t extra_bytes=mrt?36*(p->NumRenderTargets-1):0;
    for(UINT i=1;i<p->NumRenderTargets;i++){
        const D3D12_RENDER_TARGET_BLEND_DESC *t=&p->BlendState.RenderTarget[p->BlendState.IndependentBlendEnable?i:0];
        if(!wh_raster_color_format(p->RTVFormats[i])||t->LogicOpEnable||(t->RenderTargetWriteMask&~15u)||
           (t->BlendEnable&&wh_integer_class((unsigned)p->RTVFormats[i])!=WH_CLEAR_NONE))return E_NOTIMPL;
        UINT words[9]={p->RTVFormats[i],t->RenderTargetWriteMask,!!t->BlendEnable,
            t->BlendEnable?(UINT)t->SrcBlend:0,t->BlendEnable?(UINT)t->DestBlend:0,t->BlendEnable?(UINT)t->BlendOp:0,
            t->BlendEnable?(UINT)t->SrcBlendAlpha:0,t->BlendEnable?(UINT)t->DestBlendAlpha:0,t->BlendEnable?(UINT)t->BlendOpAlpha:0};
        for(UINT j=0;j<9;j++)wh_put32(extra_wire+(i-1)*36+j*4,words[j]);
    }
    WhInputLayout layout={0};uint8_t spec[WH_INPUT_SPEC_MAX];size_t spec_bytes=0;
    if(p->InputLayout.NumElements){
        UINT strides[32]={0};
        if(!capture_input_layout(&p->InputLayout,&layout)||
           !(spec_bytes=wh_ia_spec(&layout,4,strides,UINT32_MAX,spec,sizeof(spec))))
            return wh_xdxr_trace_hr(__func__,__LINE__,E_INVALIDARG);
    }
    size_t v=p->VS.BytecodeLength,f=p->PS.BytecodeLength,header=(mrt||profile)?120+extra_bytes+spec_bytes:active_depth?116+spec_bytes:spec_bytes?60+spec_bytes:retail_raster?56:16,n=header+r->len+v+f;
    uint8_t *packet=malloc(n+(profile?36:0)),result[8];Pipeline *o=calloc(1,sizeof(*o));if(!packet||!o){free(packet);free(o);return wh_xdxr_trace_hr(__func__,__LINE__,E_OUTOFMEMORY);}
    uint8_t *b=packet+(profile?36:0);
    if(profile){
        uint32_t clamp,slope;memcpy(&clamp,&p->RasterizerState.DepthBiasClamp,4);memcpy(&slope,&p->RasterizerState.SlopeScaledDepthBias,4);
        UINT words[9]={p->SampleDesc.Count,p->SampleMask,!!p->BlendState.AlphaToCoverageEnable,p->RasterizerState.FillMode,
            p->RasterizerState.CullMode,!!p->RasterizerState.FrontCounterClockwise,(UINT)p->RasterizerState.DepthBias,clamp,slope};
        for(UINT i=0;i<9;i++)wh_put32(packet+4*i,words[i]);
    }
    if(spec_bytes){
        o->input=malloc(sizeof(layout));
        if(!o->input){free(packet);free(o);return wh_xdxr_trace_hr(__func__,__LINE__,E_OUTOFMEMORY);}
        *o->input=layout;
        if(!active_depth&&!mrt&&!profile){wh_put32(b+44,(UINT)spec_bytes);memcpy(b+48,spec,spec_bytes);}
    }
    if(mrt||profile)wh_put32(b,p->NumRenderTargets);
    uint8_t *state=b+((mrt||profile)?4:0);
    wh_put32(state,(uint32_t)p->RTVFormats[0]);
    if(retail_raster){
        const UINT state[10]={native_dsv,(UINT)!!p->RasterizerState.DepthClipEnable,
            blend->RenderTargetWriteMask,(UINT)!!blend->BlendEnable,
            blend->BlendEnable?(UINT)blend->SrcBlend:0,blend->BlendEnable?(UINT)blend->DestBlend:0,
            blend->BlendEnable?(UINT)blend->BlendOp:0,blend->BlendEnable?(UINT)blend->SrcBlendAlpha:0,
            blend->BlendEnable?(UINT)blend->DestBlendAlpha:0,blend->BlendEnable?(UINT)blend->BlendOpAlpha:0};
        for(unsigned i=0;i<10;i++)wh_put32(b+((mrt||profile)?8:4)+4*i,state[i]);
    }
    if(active_depth){
        const UINT words[14]={!!ds->DepthEnable,ds->DepthEnable&&ds->DepthWriteMask==D3D12_DEPTH_WRITE_MASK_ALL,
            ds->DepthFunc,!!ds->StencilEnable,ds->StencilReadMask,ds->StencilWriteMask,
            ds->FrontFace.StencilFailOp,ds->FrontFace.StencilDepthFailOp,ds->FrontFace.StencilPassOp,ds->FrontFace.StencilFunc,
            ds->BackFace.StencilFailOp,ds->BackFace.StencilDepthFailOp,ds->BackFace.StencilPassOp,ds->BackFace.StencilFunc};
        if(ds->DepthEnable&&ds->DepthWriteMask!=D3D12_DEPTH_WRITE_MASK_ALL&&ds->DepthWriteMask!=D3D12_DEPTH_WRITE_MASK_ZERO){free(o->input);free(o);free(packet);return E_INVALIDARG;}
        for(unsigned i=0;i<14;i++)wh_put32(b+((mrt||profile)?48:44)+4*i,words[i]);
        if(!mrt&&!profile){wh_put32(b+100,(UINT)spec_bytes);if(spec_bytes)memcpy(b+104,spec,spec_bytes);}
    }else if(mrt||profile)memset(b+48,0,56);
    if(mrt||profile){wh_put32(b+104,(UINT)spec_bytes);memcpy(b+108,extra_wire,extra_bytes);if(spec_bytes)memcpy(b+108+extra_bytes,spec,spec_bytes);}
    wh_put32(b+header-12,(uint32_t)r->len);wh_put32(b+header-8,(uint32_t)v);wh_put32(b+header-4,(uint32_t)f);
    memcpy(b+header,r->bytes,r->len);memcpy(b+header+r->len,p->VS.pShaderBytecode,v);memcpy(b+header+r->len+v,p->PS.pShaderBytecode,f);
    /* Preserve complete normalized requests for both ordinary and
       capture-only PSOs, before any host creation attempt. Shader-only
       captures from earlier rejection paths are deliberately not upgraded
       into a fictitious complete profile. */
    if(captured[0]&&profile){
        if(wh_raster_capture_blob(captured,"profile-request.bin",packet,n+36))
            fprintf(stderr,"V07 PRIVATE_RASTER_PROFILE_CAPTURE complete bytes=%llu\n",(unsigned long long)(n+36));
        else fprintf(stderr,"V07 PRIVATE_RASTER_PROFILE_CAPTURE failed\n");
    }
    int recovered_split=0;
    uint8_t recovery_plan[WH_GRAPHICS_RECORD_PLAN_BYTES];
    if(!capture_only){
        hr=status(wh_rpc_call(&d->rpc,profile?112:mrt?107:active_depth?104:spec_bytes?WH_INPUT_PIPELINE_RPC:retail_raster?93:39,packet,n+(profile?36:0),result,8));
        if(retail_raster)fprintf(stderr,"V07 RETAIL_RUNTIME_PSO_RESULT color=%u dsv=%u hr=%08lx\n",(unsigned)p->RTVFormats[0],(unsigned)p->DSVFormat,(unsigned long)(uint32_t)hr);
        const char *execute=getenv("WORMHOLE_NATIVE_RAW_GRAPHICS_EXECUTION");
        if(wh_graphics_split_recovery(hr==E_INVALIDARG,profile,raw_observe,execute&&!strcmp(execute,"1"),
           wh_raster_root_recording_profile(r,NULL,NULL,NULL,NULL,1)>=0)){
            HRESULT probe=status(wh_rpc_call(&d->rpc,130,b+header-12,12+r->len+v+f,recovery_plan,sizeof(recovery_plan)));
            if(SUCCEEDED(probe)){capture_only=1;recovered_split=1;}
            fprintf(stderr,"V07 SPLIT_ROUTE_RECOVERY hr=%08lx accepted=%u\n",(unsigned long)(uint32_t)probe,(unsigned)recovered_split);
        }
        if(!capture_only&&FAILED(hr)){free(o->input);free(o);free(packet);return wh_xdxr_trace_hr(__func__,__LINE__,hr);}
    }
    if(capture_only){
        if(!profile)fprintf(stderr,"V07 PRIVATE_RASTER_PROFILE_CAPTURE unavailable normalized_profile=0\n");
        if(!profile||!raw_observe){
            free(o->input);free(o);free(packet);
            return wh_xdxr_trace_hr(__func__,__LINE__,E_INVALIDARG);
        }
        /* Host independently checks the exact pair and raw table plan.
           This object is a diagnostic recording object, NOT an executable
           PSO. Its only draw boundary will stop without rendering. */
        uint8_t plan_wire[WH_GRAPHICS_RECORD_PLAN_BYTES];WhGraphicsRecordPlan raw_plan;
        if(recovered_split){memcpy(plan_wire,recovery_plan,sizeof(plan_wire));hr=S_OK;}
        else hr=status(wh_rpc_call(&d->rpc,WH_GRAPHICS_RAW_PLAN_RPC,b+header-12,12+r->len+v+f,
            plan_wire,sizeof(plan_wire)));
        if(SUCCEEDED(hr)&&(!wh_graphics_record_plan_decode(plan_wire,sizeof(plan_wire),&raw_plan)||raw_plan.parameter!=0))hr=E_INVALIDARG;
        if(FAILED(hr)){
            fprintf(stderr,"V07 RAW_OBSERVATION_PSO_REJECT reason=physical_plan hr=%08lx\n",(unsigned long)(uint32_t)hr);
            free(o->input);free(o);free(packet);return hr;
        }
        /* The host validated this exact root+pair before interning.
           Share only immutable shader bytes, never root state or PSOs.
           Hashes accelerate lookup; byte equality decides identity. */
        o->raw_profile_bytes=36+header-12;
        o->raw_profile=malloc(o->raw_profile_bytes);
        if(!o->raw_profile){free(o->input);free(o);free(packet);return E_OUTOFMEMORY;}
        memcpy(o->raw_profile,packet,o->raw_profile_bytes);
        const uint8_t *code=b+header+r->len;
        AcquireSRWLockExclusive(&raw_pair_lock);
        o->raw_owner=wh_raw_pair_retain(&raw_pair_pool,code,v,code+v,f,WH_RAW_PAIR_BUDGET);
        ReleaseSRWLockExclusive(&raw_pair_lock);
        if(!o->raw_owner){
            fprintf(stderr,"V07 RAW_OBSERVATION_PSO_REJECT reason=retained_pair_budget_or_allocation\n");
            free(o->raw_profile);free(o->input);free(o);free(packet);return E_OUTOFMEMORY;
        }
        o->raw_pair=o->raw_owner->bytes;o->raw_vs_bytes=v;o->raw_ps_bytes=f;free(packet);
        init_obj(&o->obj,pipeline_vt,PIPELINE,d);o->root=r;o->format=p->RTVFormats[0];o->depth_format=p->DSVFormat;
        o->depth_active=active_depth;o->normalized_profile=profile;o->retail_raster=1;o->samples=p->SampleDesc.Count;
        o->extra_count=p->NumRenderTargets-1;for(UINT i=0;i<o->extra_count;i++)o->extra_formats[i]=p->RTVFormats[i+1];
        addref(&r->obj);*out=o;
        fprintf(stderr,"V07 RAW_OBSERVATION_PSO records=%u executable=0\n",raw_plan.count);
        if(!active_depth&&p->DSVFormat!=DXGI_FORMAT_UNKNOWN)
            fprintf(stderr,"V07 INACTIVE_DEPTH_PROFILE_ACCEPT declared=%u native=%u input=%u executable=0\n",
                (UINT)p->DSVFormat,native_dsv,p->InputLayout.NumElements);
        return S_OK;
    }
    free(packet);
    if(retail_raster&&input_enabled(d)){
        unsigned kinds[32];UINT params=wh_retail_raster_roots(r,kinds,NULL);int has_table=0;
        for(UINT i=0;i<params;i++)if(kinds[i]==0||kinds[i]==1)has_table=1;
        if(has_table){
            uint8_t plan[2052];HRESULT query=status(wh_rpc_call(&d->rpc,111,result,8,plan,sizeof(plan)));
            UINT count=SUCCEEDED(query)?wh_get32(plan):0;
            if(SUCCEEDED(query)&&count>128)query=E_FAIL;
            if(SUCCEEDED(query)&&count){
                o->table_plan=calloc(count,sizeof(*o->table_plan));
                if(!o->table_plan)query=E_OUTOFMEMORY;
                else for(UINT i=0;i<count;i++)for(UINT j=0;j<4;j++)o->table_plan[i][j]=wh_get32(plan+4+16*i+4*j);
            }
            if(FAILED(query)){wh_rpc_call(&d->rpc,24,result,8,NULL,0);free(o->input);free(o->table_plan);free(o);return query;}
            o->table_count=count;
        }
    }
    init_obj(&o->obj,pipeline_vt,PIPELINE,d);o->id=wh_get64(result);o->root=r;o->format=p->RTVFormats[0];o->depth_format=p->DSVFormat;o->depth_active=active_depth;o->normalized_profile=profile;o->retail_raster=retail_raster;o->samples=p->SampleDesc.Count;o->extra_count=p->NumRenderTargets-1;for(UINT i=0;i<o->extra_count;i++)o->extra_formats[i]=p->RTVFormats[i+1];addref(&r->obj);*out=o;
    if(profile&&!active_depth&&p->DSVFormat!=DXGI_FORMAT_UNKNOWN)
        fprintf(stderr,"V07 INACTIVE_DEPTH_PROFILE_ACCEPT declared=%u native=%u input=%u executable=1\n",
            (UINT)p->DSVFormat,native_dsv,p->InputLayout.NumElements);
    return wh_xdxr_trace_hr(__func__,__LINE__,S_OK);
}
/* Trace direct slot 60 separately from slot 86 stream admission. */
/* Shared completion order across entry points. RVAs and sizes suffice to
 * correlate a retry without retaining guest pointers or shader contents. */
static void pipeline_result(UINT slot,const void *caller,HRESULT hr){
    if(!getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS"))return;
    static volatile LONG sequence;
    LONG seq=InterlockedIncrement(&sequence);
    if(seq<1||seq>16384)return;
    MEMORY_BASIC_INFORMATION region;
    uintptr_t rva=0;
    if(VirtualQuery(caller,&region,sizeof(region))&&region.AllocationBase==GetModuleHandleW(NULL))
        rva=(uintptr_t)caller-(uintptr_t)region.AllocationBase;
    fprintf(stderr,"V07 PIPELINE_RESULT seq=%ld slot=%u rva=%llx hr=%08lx\n",
            seq,slot,(unsigned long long)rva,(unsigned long)(uint32_t)hr);
}
static HRESULT WINAPI retail_graphics_slot60(Device *d,const D3D12_GRAPHICS_PIPELINE_STATE_DESC *p,UINT extensions,const void *ext,const GUID *iid,void **out){
    HRESULT hr=create_graphics_pipeline(d,p,extensions,ext,iid,out);
    static volatile LONG sequence;
    if(getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS")&&InterlockedIncrement(&sequence)<=256){
        MEMORY_BASIC_INFORMATION region;const void *caller=__builtin_return_address(0);uint64_t rva=0;
        if(VirtualQuery(caller,&region,sizeof(region))&&region.AllocationBase==GetModuleHandleW(NULL))
            rva=(uintptr_t)caller-(uintptr_t)region.AllocationBase;
        D3D12_GRAPHICS_PIPELINE_STATE_DESC state={0};SIZE_T got=0;
        int available=p&&ReadProcessMemory(GetCurrentProcess(),p,&state,sizeof(state),&got)&&got==sizeof(state);
        fprintf(stderr,"V07 DIRECT_GRAPHICS_RESULT slot=60 rva=%llx metadata=%u vs_bytes=%llu ps_bytes=%llu cached_bytes=%llu targets=%u extensions=%u hr=%08lx object=%u\n",
            (unsigned long long)rva,available,(unsigned long long)state.VS.BytecodeLength,(unsigned long long)state.PS.BytecodeLength,
            (unsigned long long)state.CachedPSO.CachedBlobSizeInBytes,state.NumRenderTargets,extensions,(unsigned long)(uint32_t)hr,(UINT)SUCCEEDED(hr));
    }
    pipeline_result(60,__builtin_return_address(0),hr);
    return hr;
}
/* Diagnostic metadata only: no shader contents, guest pointers or raw code. */
static void bvh_native_header(const uint8_t *b,size_t n){
    if(n<16||memcmp(b,"FSPX",4)||wh_get32(b+4)!=1||wh_get32(b+12)!=n)return;
    unsigned count=wh_get32(b+8);
    if(!count||count>4096||count>(n-16)/16)return;
    size_t floor=16+(size_t)count*16;
    for(unsigned i=0;i<count;i++){
        const uint8_t *entry=b+16+(size_t)i*16;
        unsigned kind=wh_get32(entry),off=wh_get32(entry+4),len=wh_get32(entry+8);
        if(off<floor||off>n||len>n-off)continue;
        if(kind==0&&len>=28){
            const uint8_t *c=b+off;
            unsigned xy=wh_get32(c+12),z=wh_get32(c+16);
            fprintf(stderr,"V07 BVH_FSPX threads=%u,%u,%u wave=%u rsrc1=0x%08x rsrc2=0x%08x config2=0x%08x config4=0x%08x\n",xy&65535,xy>>16,z&65535,(z&(1u<<20))?32:64,wh_get32(c+20),wh_get32(c+24),wh_get32(c+8),z);
        }
        if(kind==6)fprintf(stderr,"V07 BVH_NATIVE_CODE bytes=%u\n",len);
    }
}
static void bvh_shader_contract(const void *source,size_t n){
    if(!source||!n||n>1048576){fprintf(stderr,"V07 BVH_SHADER invalid_size=%llu\n",(unsigned long long)n);return;}
    uint8_t *b=malloc(n);SIZE_T got=0;
    if(!b)return;
    if(!ReadProcessMemory(GetCurrentProcess(),source,b,n,&got)||got!=n){free(b);return;}
    uint64_t hash=UINT64_C(14695981039346656037);
    for(size_t i=0;i<n;i++){hash^=b[i];hash*=UINT64_C(1099511628211);}
    fprintf(stderr,"V07 BVH_SHADER bytes=%llu fnv64=%016llx format=%s\n",(unsigned long long)n,(unsigned long long)hash,n>=4&&!memcmp(b,"DXBC",4)?"DXBC":n>=4&&!memcmp(b,"FSPX",4)?"FSPX":"other");
    if(n>=4&&!memcmp(b,"FSPX",4))bvh_native_header(b,n);
    if(n>=32&&!memcmp(b,"DXBC",4)&&wh_get32(b+20)==1&&wh_get32(b+24)==n){
        unsigned count=wh_get32(b+28);
        if(count&&count<=4096&&count<=(n-32)/4){
            size_t floor=32+(size_t)count*4;
            for(unsigned i=0;i<count;i++){
                unsigned at=wh_get32(b+32+4*i);
                if(at<floor||at>n-8)continue;
                unsigned len=wh_get32(b+at+4);
                if(len>n-at-8)continue;
                const uint8_t *q=b+at+8;
                char tag[5];for(unsigned j=0;j<4;j++){unsigned ch=b[at+j];tag[j]=(ch>=32&&ch<=126)?(char)ch:'?';}tag[4]=0;
                fprintf(stderr,"V07 BVH_PART tag=%s bytes=%u\n",tag,len);
                if(!memcmp(tag,"PSV0",4)&&len>=52&&wh_get32(q)>=48&&wh_get32(q)<=len-4){
                    const uint8_t *v=q+4;
                    fprintf(stderr,"V07 BVH_PSV stage=%u threads=%u,%u,%u wave_min=%u wave_max=%u\n",(unsigned)v[24],wh_get32(v+36),wh_get32(v+40),wh_get32(v+44),wh_get32(v+16),wh_get32(v+20));
                }
                if(!memcmp(tag,"DXIL",4)&&len>=28)fprintf(stderr,"V07 BVH_DXIL program=0x%08x xdat=%u\n",wh_get32(q),(unsigned)(!memcmp(q+24,"XDAT",4)));
                if(!memcmp(tag,"ACCC",4)||!memcmp(tag,"FSPX",4))bvh_native_header(q,len);
            }
        }
    }
    free(b);fflush(stderr);
}
static HRESULT WINAPI create_compute_pipeline(Device *d,const D3D12_COMPUTE_PIPELINE_STATE_DESC *p,UINT extensions,const void *ext,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12PipelineState,out);if(FAILED(hr))return wh_xdxr_trace_hr(__func__,__LINE__,hr);
    if(!d->compute_enabled||!p||extensions||ext||p->NodeMask>1||p->Flags||p->CachedPSO.CachedBlobSizeInBytes)return wh_xdxr_trace_hr(__func__,__LINE__,E_NOTIMPL);
    Root *r=(Root *)p->pRootSignature;
    if(getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS")&&child(r?&r->obj:NULL,d,ROOT)&&r->metadata_only){
        static volatile LONG observed;
        if(InterlockedIncrement(&observed)<=8){
            fprintf(stderr,"V07 BVH_PIPELINE_REQUEST root_bytes=%llu metadata_only=%d compute=%d node=%u flags=%u extensions=%u cached_bytes=%llu\n",(unsigned long long)r->len,r->metadata_only,r->compute,p->NodeMask,(unsigned)p->Flags,extensions,(unsigned long long)p->CachedPSO.CachedBlobSizeInBytes);
            bvh_shader_contract(p->CS.pShaderBytecode,p->CS.BytecodeLength);
        }
    }
    if(!child(r?&r->obj:NULL,d,ROOT)||!r->compute||!p->CS.pShaderBytecode||!p->CS.BytecodeLength||p->CS.BytecodeLength>1048576||!r->len||r->len>1048576)return wh_xdxr_trace_hr(__func__,__LINE__,E_INVALIDARG);
    int retail_compute=r->metadata_only&&(d->obj.vt==retail_device_vt||d->descriptor_heaps)&&getenv("WORMHOLE_NATIVE_RETAIL_COMPUTE");
    if(r->metadata_only&&!retail_compute)return wh_xdxr_trace_hr(__func__,__LINE__,E_INVALIDARG);
    size_t n=8+r->len+p->CS.BytecodeLength;uint8_t *b=malloc(n),result[8];Pipeline *o=calloc(1,sizeof(*o));
    if(!b||!o){free(b);free(o);return wh_xdxr_trace_hr(__func__,__LINE__,E_OUTOFMEMORY);}
    wh_put32(b,(uint32_t)r->len);wh_put32(b+4,(uint32_t)p->CS.BytecodeLength);memcpy(b+8,r->bytes,r->len);memcpy(b+8+r->len,p->CS.pShaderBytecode,p->CS.BytecodeLength);
    hr=status(wh_rpc_call(&d->rpc,retail_compute?71:35,b,n,result,8));free(b);if(FAILED(hr)){free(o);return wh_xdxr_trace_hr(__func__,__LINE__,hr);}
    init_obj(&o->obj,pipeline_vt,PIPELINE,d);o->compute=1;o->retail_compute=retail_compute;o->id=wh_get64(result);o->root=r;addref(&r->obj);*out=o;
    if(retail_compute)fprintf(stderr,"V07 RETAIL_COMPUTE_CREATED id=%llu dispatch_qualified=0\n",(unsigned long long)o->id);
    return wh_xdxr_trace_hr(__func__,__LINE__,S_OK);
}
// Measured Xbox slot 67: root followed by four (pointer,size) pairs.
// Build one exact native identity, including optional unknown sections.
typedef struct { const void *data; uint64_t bytes; } NativePart;
typedef struct { Root *root; NativePart parts[4]; } NativeComputeDesc;
_Static_assert(sizeof(NativePart)==16,"native part ABI");
_Static_assert(offsetof(NativeComputeDesc,parts)==8&&sizeof(NativeComputeDesc)==72,"native compute ABI");
/* Standard x64 pipeline stream subset. Xbox-only records are not silently
 * skipped. The legacy constructors remain the authority for executable PSOs. */
typedef struct { SIZE_T SizeInBytes; const void *stream; } WhPipelineStream;
typedef struct { DXGI_FORMAT formats[8]; UINT count; } WhStreamFormats;
typedef struct { D3D12_DEPTH_STENCIL_DESC common; BOOL bounds; } WhDepth1;
typedef struct { UINT count; const void *locations; UINT flags; } WhViewInstances;
typedef struct { D3D12_GRAPHICS_PIPELINE_STATE_DESC g; D3D12_SHADER_BYTECODE cs,as,ms; UINT64 seen; } WhParsedStream;
_Static_assert(sizeof(WhPipelineStream)==16 && sizeof(void*)==8,"x64 stream ABI");
_Static_assert(sizeof(WhStreamFormats)==36 && sizeof(WhDepth1)==56,"stream payload ABI");
/* Report a bounded sample of each failed stream validation. The game makes
 * thousands of requests, so logging every rejected field obscures causality. */
static HRESULT wh_stream_validation_failure(const char *reason,UINT detail,HRESULT hr,int trace){
    static volatile LONG sequence;
    if(trace){
        LONG seq=InterlockedIncrement(&sequence);
        if(seq<=64||(seq>0&&(seq%1024)==0))
            fprintf(stderr,"V07 STREAM_VALIDATION_FAILURE seq=%ld reason=%s detail=%u hr=%08lx\n",
                (long)seq,reason,detail,(unsigned long)(uint32_t)hr);
    }
    return hr;
}
static HRESULT wh_parse_pipeline_stream(const uint8_t *b,SIZE_T n,WhParsedStream *p,int trace){
    memset(p,0,sizeof(*p));
    p->g.SampleMask=UINT32_MAX;p->g.SampleDesc.Count=1;
    p->g.RasterizerState.FillMode=D3D12_FILL_MODE_SOLID;p->g.RasterizerState.CullMode=D3D12_CULL_MODE_BACK;p->g.RasterizerState.DepthClipEnable=TRUE;
    p->g.DepthStencilState.DepthEnable=TRUE;p->g.DepthStencilState.DepthWriteMask=D3D12_DEPTH_WRITE_MASK_ALL;p->g.DepthStencilState.DepthFunc=D3D12_COMPARISON_FUNC_LESS;
    for(unsigned i=0;i<8;i++){D3D12_RENDER_TARGET_BLEND_DESC *r=&p->g.BlendState.RenderTarget[i];r->SrcBlend=D3D12_BLEND_ONE;r->DestBlend=D3D12_BLEND_ZERO;r->BlendOp=D3D12_BLEND_OP_ADD;r->SrcBlendAlpha=D3D12_BLEND_ONE;r->DestBlendAlpha=D3D12_BLEND_ZERO;r->BlendOpAlpha=D3D12_BLEND_OP_ADD;r->LogicOp=D3D12_LOGIC_OP_NOOP;r->RenderTargetWriteMask=15;}
    if(!b||!n||n>65536||(n&7))return E_INVALIDARG;
    for(SIZE_T at=0;at<n;){
        UINT tag;memcpy(&tag,b+at,4);SIZE_T off=0,bytes=0;void *dst=NULL;
        WhStreamFormats formats={0};WhDepth1 depth={0};WhViewInstances views={0};
#define WH_FIELD(field) do{off=(4+__alignof__(field)-1)&~((SIZE_T)__alignof__(field)-1);bytes=sizeof(field);dst=&(field);}while(0)
        switch(tag){
          case 0:WH_FIELD(p->g.pRootSignature);break;
          case 1:WH_FIELD(p->g.VS);break; case 2:WH_FIELD(p->g.PS);break;
          case 3:WH_FIELD(p->g.DS);break; case 4:WH_FIELD(p->g.HS);break; case 5:WH_FIELD(p->g.GS);break;
          case 6:WH_FIELD(p->cs);break;case 7:WH_FIELD(p->g.StreamOutput);break;
          case 8:WH_FIELD(p->g.BlendState);break;case 9:WH_FIELD(p->g.SampleMask);break;
          case 10:WH_FIELD(p->g.RasterizerState);break;case 11:WH_FIELD(p->g.DepthStencilState);break;
          case 12:WH_FIELD(p->g.InputLayout);break;case 13:WH_FIELD(p->g.IBStripCutValue);break;
          case 14:WH_FIELD(p->g.PrimitiveTopologyType);break;case 15:WH_FIELD(formats);break;
          case 16:WH_FIELD(p->g.DSVFormat);break;case 17:WH_FIELD(p->g.SampleDesc);break;
          case 18:WH_FIELD(p->g.NodeMask);break;case 19:WH_FIELD(p->g.CachedPSO);break;
          case 20:WH_FIELD(p->g.Flags);break;case 21:WH_FIELD(depth);break;case 22:WH_FIELD(views);break;
          case 24:WH_FIELD(p->as);break;case 25:WH_FIELD(p->ms);break;
          default:if(trace)fprintf(stderr,"V07 STREAM_REJECT tag=%u offset=%llu reason=unknown-subobject\n",tag,(unsigned long long)at);return E_NOTIMPL;
        }
#undef WH_FIELD
        SIZE_T record=(off+bytes+7)&~(SIZE_T)7;
        if(trace)fprintf(stderr,"V07 STREAM_SUBOBJECT tag=%u offset=%llu bytes=%llu\n",tag,(unsigned long long)at,(unsigned long long)record);
        UINT64 bit=UINT64_C(1)<<tag;
        if(p->seen&bit)return wh_stream_validation_failure("duplicate_subobject",tag,E_INVALIDARG,trace);
        if(record>n-at)return wh_stream_validation_failure("truncated_subobject",tag,E_INVALIDARG,trace);
        if((tag==11||tag==21)&&(p->seen&((UINT64_C(1)<<11)|(UINT64_C(1)<<21))))return wh_stream_validation_failure("conflicting_depth_state",tag,E_INVALIDARG,trace);
        memcpy(dst,b+at+off,bytes);p->seen|=bit;at+=record;
        if(tag==15){if(formats.count>8)return E_INVALIDARG;p->g.NumRenderTargets=formats.count;memcpy(p->g.RTVFormats,formats.formats,sizeof(formats.formats));}
        if(tag==21){if(depth.bounds)return E_NOTIMPL;p->g.DepthStencilState=depth.common;}
        if(tag==22&&(views.count||views.flags))return E_NOTIMPL;
    }
    if(!(p->seen&((UINT64_C(1)<<11)|(UINT64_C(1)<<21)))&&p->g.DSVFormat==DXGI_FORMAT_UNKNOWN)p->g.DepthStencilState.DepthEnable=FALSE;
    const D3D12_SHADER_BYTECODE *stages[]={&p->g.VS,&p->g.PS,&p->g.DS,&p->g.HS,&p->g.GS,&p->cs,&p->as,&p->ms};
    for(unsigned i=0;i<sizeof(stages)/sizeof(stages[0]);i++){
        if(stages[i]->BytecodeLength>1048576)return wh_stream_validation_failure("shader_extent",i,E_INVALIDARG,trace);
        if((stages[i]->pShaderBytecode==NULL)!=(stages[i]->BytecodeLength==0))return wh_stream_validation_failure(stages[i]->BytecodeLength?"missing_shader_pointer":"non_null_empty_shader",i,E_INVALIDARG,trace);
    }
    unsigned active=(p->g.VS.BytecodeLength!=0)+(p->cs.BytecodeLength!=0)+(p->ms.BytecodeLength!=0);
    if(active!=1)return wh_stream_validation_failure("active_stage_count",active,E_INVALIDARG,trace);
    if(!p->g.pRootSignature)return wh_stream_validation_failure("missing_root",0,E_INVALIDARG,trace);
    if(p->ms.BytecodeLength||p->as.BytecodeLength)return E_NOTIMPL;
    return S_OK;
}
static HRESULT WINAPI native_create_pipeline_stream_impl(Device *d,const WhPipelineStream *desc,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12PipelineState,out);if(FAILED(hr))return hr;
    if(!desc)return E_POINTER;
    WhPipelineStream s;SIZE_T read=0;
    if(!ReadProcessMemory(GetCurrentProcess(),desc,&s,sizeof(s),&read)||read!=sizeof(s)||!s.stream||((uintptr_t)s.stream&7)||!s.SizeInBytes||s.SizeInBytes>65536||(s.SizeInBytes&7))return E_INVALIDARG;
    int trace=getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS")!=NULL;
    if(trace)fprintf(stderr,"V07 STREAM_REQUEST bytes=%llu\n",(unsigned long long)s.SizeInBytes);
    uint8_t *b=malloc(s.SizeInBytes);if(!b)return E_OUTOFMEMORY;
    WhParsedStream p;
    if(!ReadProcessMemory(GetCurrentProcess(),s.stream,b,s.SizeInBytes,&read)||read!=s.SizeInBytes){free(b);return E_INVALIDARG;}
    hr=wh_parse_pipeline_stream(b,s.SizeInBytes,&p,trace);free(b);
    if(FAILED(hr)&&getenv("WORMHOLE_NATIVE_RASTER_CAPTURE_DIR")&&p.g.pRootSignature&&p.g.VS.BytecodeLength&&p.g.PS.BytecodeLength){
        Root *root=(Root*)p.g.pRootSignature;Root snapshot;SIZE_T got=0;
        if(ReadProcessMemory(GetCurrentProcess(),root,&snapshot,sizeof(snapshot),&got)&&got==sizeof(snapshot)&&
           child(&snapshot.obj,d,ROOT)&&snapshot.len&&snapshot.len<=1048576)
            wh_capture_raster(root,&p.g,"stream_validation_failed",NULL,0);
    }
    if(SUCCEEDED(hr)){
        if(trace)fprintf(stderr,"V07 STREAM_PROFILE vs=%llu ps=%llu cs=%llu node=%u flags=%u targets=%u topology=%u depth=%u cull=%u\n",(unsigned long long)p.g.VS.BytecodeLength,(unsigned long long)p.g.PS.BytecodeLength,(unsigned long long)p.cs.BytecodeLength,p.g.NodeMask,(unsigned)p.g.Flags,p.g.NumRenderTargets,(unsigned)p.g.PrimitiveTopologyType,(unsigned)p.g.DepthStencilState.DepthEnable,(unsigned)p.g.RasterizerState.CullMode);
        if(p.cs.BytecodeLength){D3D12_COMPUTE_PIPELINE_STATE_DESC c={0};c.pRootSignature=p.g.pRootSignature;c.CS=p.cs;c.NodeMask=p.g.NodeMask;c.CachedPSO=p.g.CachedPSO;c.Flags=p.g.Flags;hr=create_compute_pipeline(d,&c,0,NULL,iid,out);}
        else {
            static volatile LONG inspected;
            if(trace&&InterlockedIncrement(&inspected)<=12){
                Root *root=(Root*)p.g.pRootSignature;
                if(child(root?&root->obj:NULL,d,ROOT)){
                    fprintf(stderr,"V07 RETAIL_PSO_ROOT bytes=%llu compute=%d metadata_only=%d\n",(unsigned long long)root->len,root->compute,root->metadata_only);
                    if(root->len>=32)bvh_shader_contract(root->bytes,root->len);
                    if(root->len==92){
                        const unsigned char *raw=(const unsigned char*)root->bytes;
                        uint64_t hash=UINT64_C(14695981039346656037);
                        for(size_t j=0;j<root->len;j++)hash=(hash^raw[j])*UINT64_C(1099511628211);
                        if(hash==UINT64_C(0x5d19f626ee727316)){
                            static volatile LONG captured;
                            if(InterlockedCompareExchange(&captured,1,0)==0){
                                char hex[185];const char *digits="0123456789abcdef";
                                for(size_t j=0;j<92;j++){hex[2*j]=digits[raw[j]>>4];hex[2*j+1]=digits[raw[j]&15];}
                                hex[184]=0;
                                fprintf(stderr,"V07 PRIVATE_ROOT_CAPTURE %s\n",hex);fflush(stderr);
                            }
                        }
                    }
                }else fprintf(stderr,"V07 RETAIL_PSO_ROOT invalid-owner=1\n");
                fprintf(stderr,"V07 RETAIL_PSO_STATE input=%u vs=%llu ps=%llu ds=%llu hs=%llu gs=%llu sample=%u quality=%u mask=%08x rt=%u dsv=%u fill=%u cull=%u depthclip=%d depth=%d stencil=%d blend=%d write_mask=%u\n",
                        p.g.InputLayout.NumElements,(unsigned long long)p.g.VS.BytecodeLength,(unsigned long long)p.g.PS.BytecodeLength,(unsigned long long)p.g.DS.BytecodeLength,(unsigned long long)p.g.HS.BytecodeLength,(unsigned long long)p.g.GS.BytecodeLength,p.g.SampleDesc.Count,p.g.SampleDesc.Quality,(unsigned)p.g.SampleMask,(unsigned)p.g.RTVFormats[0],(unsigned)p.g.DSVFormat,(unsigned)p.g.RasterizerState.FillMode,(unsigned)p.g.RasterizerState.CullMode,p.g.RasterizerState.DepthClipEnable,p.g.DepthStencilState.DepthEnable,p.g.DepthStencilState.StencilEnable,p.g.BlendState.RenderTarget[0].BlendEnable,(unsigned)p.g.BlendState.RenderTarget[0].RenderTargetWriteMask);
                fprintf(stderr,"V07 RETAIL_PSO_SHADER stage=VS\n");bvh_shader_contract(p.g.VS.pShaderBytecode,p.g.VS.BytecodeLength);
                fprintf(stderr,"V07 RETAIL_PSO_SHADER stage=PS\n");bvh_shader_contract(p.g.PS.pShaderBytecode,p.g.PS.BytecodeLength);
                if(p.g.InputLayout.NumElements&&p.g.InputLayout.NumElements<=32&&p.g.InputLayout.pInputElementDescs){
                    for(UINT j=0;j<p.g.InputLayout.NumElements;j++){
                        D3D12_INPUT_ELEMENT_DESC e;SIZE_T got=0;
                        if(!ReadProcessMemory(GetCurrentProcess(),p.g.InputLayout.pInputElementDescs+j,&e,sizeof(e),&got)||got!=sizeof(e))break;
                        fprintf(stderr,"V07 RETAIL_PSO_INPUT index=%u semantic_index=%u format=%u slot=%u offset=%u class=%u step=%u\n",j,e.SemanticIndex,(unsigned)e.Format,e.InputSlot,e.AlignedByteOffset,(unsigned)e.InputSlotClass,e.InstanceDataStepRate);
                    }
                }
                fflush(stderr);
            }
            hr=create_graphics_pipeline(d,&p.g,0,NULL,iid,out);
        }
    }
    if(trace){fprintf(stderr,"V07 STREAM_RESULT hr=%08lx object=%u\n",(unsigned long)hr,*out!=NULL);fflush(stderr);}
    return hr;
}
static HRESULT WINAPI native_create_pipeline_stream(Device *d,const WhPipelineStream *desc,const GUID *iid,void **out){
    HRESULT hr=native_create_pipeline_stream_impl(d,desc,iid,out);
    pipeline_result(86,__builtin_return_address(0),hr);
    return hr;
}

static HRESULT WINAPI deserialize_compute(Device *d,const NativeComputeDesc *desc,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12PipelineState,out);if(FAILED(hr))return wh_xdxr_trace_hr(__func__,__LINE__,hr);
    if(!d->compute_enabled||!desc||!child(desc->root?&desc->root->obj:NULL,d,ROOT)||desc->root->metadata_only||!desc->root->compute)return wh_xdxr_trace_hr(__func__,__LINE__,E_INVALIDARG);
    if(desc->parts[0].bytes!=28||!desc->parts[2].bytes||desc->parts[2].bytes%4)return wh_xdxr_trace_hr(__func__,__LINE__,E_INVALIDARG);
    static const uint32_t kinds[]={0,1,6,7};
    size_t count=0,total=16;
    for(unsigned i=0;i<4;i++){
        const NativePart *p=&desc->parts[i];
        if((p->data==NULL)!=(p->bytes==0)||p->bytes>1048576||
           (p->bytes&&(total>1048576-16||p->bytes>1048576-total-16)))return wh_xdxr_trace_hr(__func__,__LINE__,E_INVALIDARG);
        if(p->bytes){count++;total+=16+(size_t)p->bytes;}
    }
    uint8_t *b=calloc(1,total);if(!b)return wh_xdxr_trace_hr(__func__,__LINE__,E_OUTOFMEMORY);
    memcpy(b,"FSPX",4);wh_put32(b+4,1);wh_put32(b+8,(uint32_t)count);wh_put32(b+12,(uint32_t)total);
    size_t at=16,offset=16+count*16;
    for(unsigned i=0;i<4;i++){
        const NativePart *p=&desc->parts[i];if(!p->bytes)continue;
        wh_put32(b+at,kinds[i]);wh_put32(b+at+4,(uint32_t)offset);wh_put32(b+at+8,(uint32_t)p->bytes);
        memcpy(b+offset,p->data,(size_t)p->bytes);offset+=(size_t)p->bytes;at+=16;
    }
    D3D12_COMPUTE_PIPELINE_STATE_DESC p={0};
    p.pRootSignature=(ID3D12RootSignature *)desc->root;p.CS=(D3D12_SHADER_BYTECODE){b,total};
    hr=create_compute_pipeline(d,&p,0,NULL,iid,out);free(b);return wh_xdxr_trace_hr(__func__,__LINE__,hr);
}
/* Retail slot 67 accepts an opaque serialized console pipeline. It is not
 * the fixture NativeComputeDesc contract. Return a recoverable refusal and
 * let the caller decide whether to create from shader bytecode (slot 62). */
static HRESULT WINAPI retail_deserialize_pipeline_x(Device *d,const void *desc,const GUID *iid,void **out){
    (void)d;(void)desc;
    HRESULT hr=check_output(iid,&IID_ID3D12PipelineState,out);
    if(SUCCEEDED(hr))hr=E_NOTIMPL;
    if(getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS")){
        fprintf(stderr,"V07 RETAIL_SERIALIZED_PSO_RESULT hr=%08lx object=%u\n",(unsigned long)(uint32_t)hr,0u);
        fflush(stderr);
    }
    pipeline_result(67,__builtin_return_address(0),hr);
    return wh_xdxr_trace_hr(__func__,__LINE__,hr);
}
/* Slot 57 has the same opaque serialized PSO ABI as slot 67, but
 * represents a precompiled graphics pipeline. No fabricated object. */
static HRESULT WINAPI retail_deserialize_graphics_x(Device *d,const void *desc,const GUID *iid,void **out){
    (void)d;(void)desc;
    HRESULT hr=check_output(iid,&IID_ID3D12PipelineState,out);
    if(SUCCEEDED(hr))hr=E_NOTIMPL;
    fprintf(stderr,"V07 RETAIL_SERIALIZED_GRAPHICS_RESULT hr=%08lx object=0\n",(unsigned long)(uint32_t)hr);
    if(getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS")){
        static volatile LONG sequence;
        LONG seq=InterlockedIncrement(&sequence);
        if(seq<=16384){
            MEMORY_BASIC_INFORMATION region;const void *caller=__builtin_return_address(0);
            if(VirtualQuery(caller,&region,sizeof(region))&&region.AllocationBase==GetModuleHandleW(NULL))
                fprintf(stderr,"V07 SERIALIZED_GRAPHICS_CALLER rva=%llx desc_present=%u hr=%08lx\n",
                    (unsigned long long)((uintptr_t)caller-(uintptr_t)region.AllocationBase),desc!=NULL,(unsigned long)(uint32_t)hr);
            /* A bounded, process-local prefix fingerprint, not a PSO identity.
             * No pointer traversal, raw bytes or shader capture. */
            BYTE header[32];SIZE_T got=0;
            if(desc&&ReadProcessMemory(GetCurrentProcess(),desc,header,sizeof(header),&got)&&got==sizeof(header)){
                uint64_t hash=UINT64_C(14695981039346656037);
                for(size_t i=0;i<sizeof(header);i++){hash^=header[i];hash*=UINT64_C(1099511628211);}
                fprintf(stderr,"V07 SERIALIZED_GRAPHICS_HEADER bytes=32 fingerprint=%016llx\n",(unsigned long long)hash);
            }else fprintf(stderr,"V07 SERIALIZED_GRAPHICS_HEADER unreadable=1\n");
        }
    }
    fflush(stderr);
    pipeline_result(57,__builtin_return_address(0),hr);
    return hr;
}
/* Capture original local inputs before the metadata-only root rejection.
 * This is deliberately separate from executable pipeline admission. */
static void wh_capture_compute(Device *d,const D3D12_COMPUTE_PIPELINE_STATE_DESC *p){
    char base[1024],dir[1200],state[512];
    DWORD n=GetEnvironmentVariableA("WORMHOLE_NATIVE_COMPUTE_CAPTURE_DIR",base,sizeof(base));
    if(n<3||n>=sizeof(base)||base[1]!=':'||(base[2]!='\\'&&base[2]!='/')||!p)return;
    DWORD attr=GetFileAttributesA(base);if(attr==INVALID_FILE_ATTRIBUTES||!(attr&FILE_ATTRIBUTE_DIRECTORY)||(attr&FILE_ATTRIBUTE_REPARSE_POINT))return;
    Root *r=(Root *)p->pRootSignature;
    if(!child(r?&r->obj:NULL,d,ROOT)||!r->len||r->len>1048576||!p->CS.pShaderBytecode||!p->CS.BytecodeLength||p->CS.BytecodeLength>1048576)return;
    static volatile LONG sequence;LONG seq=InterlockedIncrement(&sequence);if(seq<1||seq>128)return;
    int len=snprintf(dir,sizeof(dir),"%s\\cs-%lu-%ld",base,(unsigned long)GetCurrentProcessId(),(long)seq);
    if(len<0||(size_t)len>=sizeof(dir)||!CreateDirectoryA(dir,NULL))return;
    if(!wh_raster_capture_blob(dir,"root.dxbc",r->bytes,r->len)||!wh_raster_capture_blob(dir,"cs.dxbc",p->CS.pShaderBytecode,p->CS.BytecodeLength))return;
    len=snprintf(state,sizeof(state),"{\"node\":%u,\"flags\":%u,\"metadata_only\":%u,\"root_bytes\":%llu,\"shader_bytes\":%llu}\n",p->NodeMask,(unsigned)p->Flags,(unsigned)!!r->metadata_only,(unsigned long long)r->len,(unsigned long long)p->CS.BytecodeLength);
    if(len>0&&(size_t)len<sizeof(state)&&wh_raster_capture_blob(dir,"state.json",state,(SIZE_T)len))fprintf(stderr,"V07 PRIVATE_COMPUTE_CAPTURE complete seq=%ld\n",(long)seq);
}
static HRESULT WINAPI retail_create_compute_pipeline_x_impl(Device *d,const D3D12_COMPUTE_PIPELINE_STATE_DESC *p,UINT extensions,const void *ext,const GUID *iid,void **out){
    wh_capture_compute(d,p);
    HRESULT hr=create_compute_pipeline(d,p,extensions,ext,iid,out);
    if(getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS")){
        fprintf(stderr,"V07 RETAIL_COMPUTE_X_RESULT hr=%08lx object=%u\n",(unsigned long)(uint32_t)hr,(unsigned)(SUCCEEDED(hr)&&out&&*out));
        fflush(stderr);
    }
    return hr;
}
static HRESULT WINAPI retail_create_compute_pipeline_x(Device *d,const D3D12_COMPUTE_PIPELINE_STATE_DESC *p,UINT extensions,const void *ext,const GUID *iid,void **out){
    HRESULT hr=retail_create_compute_pipeline_x_impl(d,p,extensions,ext,iid,out);
    pipeline_result(62,__builtin_return_address(0),hr);
    return hr;
}
static HRESULT WINAPI create_list(Device *d,const uint32_t *desc,Allocator *a,void *initial,const GUID *iid,void **out){
    int extended=d->obj.vt==retail_device_vt && equal(iid,&xbox_list6);
    HRESULT hr=check_output(iid,extended?&xbox_list6:&IID_ID3D12GraphicsCommandList,out);if(FAILED(hr))return hr;
    if(!desc||!child(a?&a->obj:NULL,d,ALLOC))return E_INVALIDARG;
    /* The retail startup pools request the base interface with flags 6.
     * Command storage and its lifetime are owned by this provider. */
    int pool_list=d->obj.vt==retail_device_vt && !extended && desc[1]==6 &&
        (a->type==D3D12_COMMAND_LIST_TYPE_DIRECT || a->type==D3D12_COMMAND_LIST_TYPE_COMPUTE);
    if(desc[0]!=(uint32_t)a->type || desc[2]!=1 || desc[3]!=0 || initial ||
       (desc[1]!=0 && !(extended && desc[1]==2) && !pool_list))return E_NOTIMPL;
    List *l=calloc(1,sizeof(*l));if(!l)return E_OUTOFMEMORY;
    l->pool_list=pool_list;
    if (extended && a->type!=D3D12_COMMAND_LIST_TYPE_DIRECT && a->type!=D3D12_COMMAND_LIST_TYPE_COMPUTE){
        free(l);return E_NOTIMPL;
    }
    if (extended && getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS"))
        fprintf(stderr,"WORMHOLE_NATIVE_RETAIL_LIST6 type=%u flags=%u\n",(unsigned)a->type,desc[1]);
    init_obj(&l->obj,extended?retail_list6_vt:list_vt,LIST,d);addref(&a->obj);l->allocator=a;l->generation=a->generation;l->phase=FRESH;*out=l;return S_OK;
}
static D3D12_COMMAND_LIST_TYPE WINAPI list_type(List *l){return l->allocator->type;}
static HRESULT WINAPI reset_list(List *l,Allocator *a,void *initial){
    if(initial)return E_NOTIMPL;
    if(!wh_allocator_native_storage(&l->allocator->command_memory,l->write_cursor,l->packet_end))return E_NOTIMPL;
    if(!child(a?&a->obj:NULL,l->obj.parent,ALLOC)||a->recording||l->phase==OPEN||a->type!=l->allocator->type)return E_INVALIDARG;
    addref(&a->obj);clear_list(l);release(&l->allocator->obj);
    l->allocator=a;l->generation=a->generation;l->phase=OPEN;l->error=S_OK;a->recording=1;return S_OK;
}
/* Candidate retail pool reset: the observed call passes a list, a candidate
 * allocator and two zero arguments, then checks the signed status. Admit
 * only the native-owned closed pool-list subset. Unknown ABI variants fail. */
static HRESULT WINAPI retail_pool_reset_139(List *l,Allocator *a,uintptr_t arg3,uintptr_t arg4){
    if(!l||l->obj.vt!=list_vt||l->obj.kind!=LIST||!l->obj.parent||
       l->obj.parent->obj.vt!=retail_device_vt||!l->pool_list||arg3||arg4){
        report_missing_caller("GraphicsCommandList",139,__builtin_return_address(0));
        return E_NOTIMPL;
    }
    Obj candidate={0};SIZE_T got=0;
    if(!a||!ReadProcessMemory(GetCurrentProcess(),a,&candidate,sizeof(candidate),&got)||
       got!=sizeof(candidate)||candidate.vt!=alloc_vt||candidate.kind!=ALLOC||
       candidate.parent!=l->obj.parent||candidate.refs<=0)return E_INVALIDARG;
    if(l->phase!=CLOSED||a->recording||a->type!=l->allocator->type)return E_INVALIDARG;
    if(!a->command_memory.callback||InterlockedCompareExchange(&a->deferred,0,0)||
       l->write_cursor||l->packet_end)return E_NOTIMPL;
    HRESULT hr=reset_list(l,a,NULL);
    if(SUCCEEDED(hr)){
        static volatile LONG reports;
        if(InterlockedIncrement(&reports)<=32)
            fprintf(stderr,"V07 RETAIL_POOL_RESET_139 type=%u storage=native\n",(unsigned)a->type);
    }
    return hr;
}
/* Whole-resource enhanced transitions on native-owned color images.
 * words[0]==0 is a guest state transition; words[1]==WIRE_GLOBAL_BARRIER
 * additionally requires a real Vulkan memory dependency at this position.
 * Native layouts remain tracked independently and transition at use. */
/* The title can allocate real native images at guest virtual addresses.
 * Address identity is not a GPU pointer. A legacy metadata-only address
 * reservation is insufficient for execution: claim the whole native extent
 * exclusively before the first recorded use. Never promote an alias or a
 * projected XG/CPU-backed resource. All future addressed allocations consult
 * the same lock and the permanent execution claim until final Release. */
static const char *retail_mapping_error(uint64_t address,uint64_t bytes,uint64_t *checked);
static int addressed_attachment_execution(Resource *r){
    if(!r->attachment_addressed)return 1;
    if(!r->guest_va||!r->attachment_bytes||r->attachment_bytes>UINT64_MAX-r->guest_va||
       r->backing||r->retail_addressed||r->xg_addressed||
       (!retail_attachment_desc(&r->desc)&&!retail_addressed_color_desc(&r->desc)))return 0;
    uint64_t checked=r->guest_va;
    const char *reason=retail_mapping_error(r->guest_va,r->attachment_bytes,&checked);
    if(reason){fprintf(stderr,"V07 ADDRESSED_ATTACHMENT_EXECUTION_REJECT reason=%s format=%u samples=%u\n",reason,
        (unsigned)r->desc.Format,r->desc.SampleDesc.Count);return 0;}
    const uint64_t end=r->guest_va+r->attachment_bytes;
    Device *d=r->obj.parent;
    int ok=1,found=0;
    AcquireSRWLockExclusive(&d->addressed_lock);
    /* A successful prior claim already excludes later overlapping creation
     * under this lock. Retain the mapping check, but skip a quadratic scan
     * across live attachments on every draw/descriptor bind. */
    if(r->attachment_execution){ReleaseSRWLockExclusive(&d->addressed_lock);return 1;}
    for(Resource *p=d->addressed_attachments;p;p=p->addressed_next){
        if(p==r){found=1;continue;}
        const uint64_t bytes=p->xg_addressed?p->xg_bytes:p->attachment_bytes;
        if(bytes&&r->guest_va<p->guest_va+bytes&&p->guest_va<end){ok=0;break;}
    }
    if(ok)for(Resource *p=d->addressed_buffers;p;p=p->addressed_next){
        if(r->guest_va<p->guest_va+p->desc.Width&&p->guest_va<end){ok=0;break;}
    }
    const int first=ok&&found&&!r->attachment_execution;
    if(ok&&found)r->attachment_execution=1;
    ReleaseSRWLockExclusive(&d->addressed_lock);
    if(first)fprintf(stderr,"V07 ADDRESSED_ATTACHMENT_EXECUTION_OWNED format=%u samples=%u bytes=%llu\n",
        (unsigned)r->desc.Format,r->desc.SampleDesc.Count,(unsigned long long)r->attachment_bytes);
    if(!ok||!found)fprintf(stderr,"V07 ADDRESSED_ATTACHMENT_EXECUTION_REJECT reason=alias_or_unregistered format=%u samples=%u\n",
        (unsigned)r->desc.Format,r->desc.SampleDesc.Count);
    return ok&&found;
}
static int barrier_image_owned(Resource *r){
    return r&&r->id&&r->desc.Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D&&
        (texture_desc(&r->desc)||retail_msaa_desc(&r->desc)||retail_native_color_desc(&r->desc))&&
        r->desc.MipLevels==1&&r->desc.DepthOrArraySize==1&&!r->reserved&&!r->mapped&&
        !r->backing&&!r->retail_addressed&&!r->xg_addressed&&resource_resident(r)&&addressed_attachment_execution(r);
}
/* Guest legacy-state projection for native-owned single-subresource images.
 * A full native dependency is deliberately stronger than the guest's
 * specified stage scopes. Keep unsupported layouts and ownership separate. */
static int enhanced_state_supported(const Resource *r,D3D12_RESOURCE_STATES state){
    unsigned flags=texture_host_flags(&r->desc);
    const UINT shader=D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE|D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
    if(state==D3D12_RESOURCE_STATE_COMMON||state==D3D12_RESOURCE_STATE_COPY_SOURCE||
       state==D3D12_RESOURCE_STATE_COPY_DEST)return 1;
    if(state==D3D12_RESOURCE_STATE_RENDER_TARGET)return (flags&1u)!=0;
    if(state==D3D12_RESOURCE_STATE_UNORDERED_ACCESS)return (flags&4u)!=0;
    return state==shader&&!(flags&8u);
}
static int enhanced_metadata(const ImageOp *op){
    return !op->words[0]&&op->words[1]==WIRE_GLOBAL_BARRIER&&!op->buffer&&!op->pipeline&&
        barrier_image_owned(op->image)&&enhanced_state_supported(op->image,op->before)&&enhanced_state_supported(op->image,op->after);
}
static int segment_metadata_only(const List *l){
    for(unsigned i=0;i<l->image_count;i++)if(!enhanced_metadata(&l->images[i]))return 0;
    return 1;
}
static HRESULT WINAPI close_list(List *l){
    if(l->phase==CLOSED)return E_FAIL;
    if(l->phase==OPEN)l->allocator->recording=0;
    if(!wh_allocator_native_storage(&l->allocator->command_memory,l->write_cursor,l->packet_end))l->error=E_NOTIMPL;
    if(l->pool_list && l->phase==FRESH && SUCCEEDED(l->error) &&
       getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS")){
        unsigned compute=l->allocator->type==D3D12_COMMAND_LIST_TYPE_COMPUTE;
        LONG count=InterlockedIncrement(&l->obj.parent->closed_pool_lists[compute]);
        if(count==1 || count==(compute?64:512))
            fprintf(stderr,"WORMHOLE_NATIVE_RETAIL_POOL_CLOSE type=%u count=%ld\n",
                    (unsigned)l->allocator->type,count);
    }
    for(unsigned i=0;i<l->timestamp_count;i++){
        TimestampOp *op=&l->timestamps[i];
        if(!op->heap&&op->dst&&!backing_live(op->dst))l->error=E_FAIL;
    }
    if(l->wait64_resource&&(l->wait64_position>l->ordered_count||
       !segment_metadata_only(l)||l->dispatch_count||!backing_live(l->wait64_resource)))l->error=E_NOTIMPL;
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
       (dst->backing&&!dst->retail_addressed&&(!l->obj.parent->xmem_writeback||dst->state!=D3D12_RESOURCE_STATE_COPY_DEST||!backing_live(dst)))||!backing_live(src)||(!dst->retail_addressed&&dst->heap.Type!=D3D12_HEAP_TYPE_READBACK&&!dst->placed&&!dst->reserved)||(!src->retail_addressed&&src->heap.Type!=D3D12_HEAP_TYPE_UPLOAD&&!src->placed&&!src->reserved)||
       !range(dst,doff,n)||!range(src,so,n)||doff%4||so%4||n%4||l->count==64){l->error=E_INVALIDARG;return;}
    if((src->retail_addressed||dst->retail_addressed)&&n>(WH_MAX_RUNS-1)*WH_PAGE){l->error=E_NOTIMPL;return;}
    if(mixed&&(src->reserved||dst->reserved||
        (((src->backing&&!src->retail_addressed)||(dst->backing&&!dst->retail_addressed))&&
        (!l->obj.parent->xmem_access||!l->obj.parent->xmem_writeback)))){l->error=E_NOTIMPL;return;}
    if(!resource_resident(src)||!resource_resident(dst)||!sparse_range(src,so,n)||!sparse_range(dst,doff,n)){l->error=E_INVALIDARG;return;}
    if(l->ordered_count>=192){l->error=E_INVALIDARG;return;}l->ordered[l->ordered_count++]=(uint8_t)l->count;
    addref(&src->obj);addref(&dst->obj);l->copies[l->count++]=(Copy){src,dst,so,doff,n};
}
static int descriptor_type(Device *d,D3D12_DESCRIPTOR_HEAP_TYPE type){
    return type==D3D12_DESCRIPTOR_HEAP_TYPE_RTV||type==D3D12_DESCRIPTOR_HEAP_TYPE_DSV||
        (d->descriptor_heaps&&(type==D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV||type==D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER));
}
static HRESULT WINAPI create_heap(Device *d,const D3D12_DESCRIPTOR_HEAP_DESC *desc,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12DescriptorHeap,out);if(FAILED(hr))return hr;
    if(!desc||!descriptor_type(d,desc->Type)||!desc->NumDescriptors||desc->NodeMask>1)return E_NOTIMPL;
    if(desc->Flags!=D3D12_DESCRIPTOR_HEAP_FLAG_NONE&&desc->Flags!=D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE)return E_INVALIDARG;
    if(desc->Type>=D3D12_DESCRIPTOR_HEAP_TYPE_RTV&&desc->Flags!=D3D12_DESCRIPTOR_HEAP_FLAG_NONE)return E_INVALIDARG;
    unsigned limit=d->descriptor_heaps?WH_DESCRIPTOR_MAX:64;
    if(desc->Type==D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER)limit=2048;
    if(desc->NumDescriptors>limit)return E_OUTOFMEMORY;
    uint64_t extent=(uint64_t)desc->NumDescriptors*WH_DESCRIPTOR_STRIDE;
    Heap *h=calloc(1,sizeof(*h)+(size_t)desc->NumDescriptors*sizeof(Descriptor));if(!h)return E_OUTOFMEMORY;
    AcquireSRWLockExclusive(&d->heap_lock);
    if(desc->NumDescriptors>WH_DESCRIPTOR_TOTAL-d->descriptor_count||
       d->next_descriptor>WH_DESCRIPTOR_GPU_TAG-extent-WH_DESCRIPTOR_STRIDE){
        ReleaseSRWLockExclusive(&d->heap_lock);free(h);return E_OUTOFMEMORY;
    }
    init_obj(&h->obj,heap_vt,HEAP,d);h->desc=*desc;h->base=d->next_descriptor;d->next_descriptor+=extent+WH_DESCRIPTOR_STRIDE;
    h->next=d->heaps;d->heaps=h;d->descriptor_count+=desc->NumDescriptors;
    ReleaseSRWLockExclusive(&d->heap_lock);*out=h;return S_OK;
}
static UINT WINAPI increment_size(Device *d,D3D12_DESCRIPTOR_HEAP_TYPE type){if(!descriptor_type(d,type))fatal("unsupported descriptor type");return WH_DESCRIPTOR_STRIDE;}
static D3D12_DESCRIPTOR_HEAP_DESC * WINAPI heap_desc(Heap *h,D3D12_DESCRIPTOR_HEAP_DESC *out){if(!out)fatal("null heap desc");*out=h->desc;return out;}
static SIZE_T WINAPI cpu_handle(Heap *h){return (SIZE_T)h->base;}
/* Opaque handles in the staged metadata profile, not yet shader arena VAs. */
static UINT64 WINAPI gpu_handle(Heap *h){if(h->desc.Flags!=D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE)return 0;
    return h->free_arena?h->base:h->base|WH_DESCRIPTOR_GPU_TAG;}
/* The caller holds the device heap lock while following the registry. */
static Heap *heap_for_span(Device *d,D3D12_DESCRIPTOR_HEAP_TYPE type,uint64_t handle,UINT count){
    if(!count)return NULL;
    for(Heap *h=d->heaps;h;h=h->next){
        if(h->desc.Type!=type||handle<h->base||(handle-h->base)%WH_DESCRIPTOR_STRIDE)continue;
        uint64_t index=(handle-h->base)/WH_DESCRIPTOR_STRIDE;
        if(index<h->desc.NumDescriptors&&count<=h->desc.NumDescriptors-index)return h;
    }
    return NULL;
}
static Descriptor *descriptor_span(Device *d,D3D12_DESCRIPTOR_HEAP_TYPE type,uint64_t handle,UINT count){
    if(!descriptor_type(d,type))return NULL;
    AcquireSRWLockShared(&d->heap_lock);
    Heap *h=heap_for_span(d,type,handle,count);
    Descriptor *result=NULL;
    if(h&&(!h->free_arena||type==D3D12_DESCRIPTOR_HEAP_TYPE_RTV||type==D3D12_DESCRIPTOR_HEAP_TYPE_DSV))
        result=&h->slots[(handle-h->base)/WH_DESCRIPTOR_STRIDE];
    ReleaseSRWLockShared(&d->heap_lock);
    return result;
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
    if(r->desc.Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE2D||!(r->desc.Flags&D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET)||r->desc.MipLevels!=1||r->desc.DepthOrArraySize!=1)return 0;
    if(r->desc.SampleDesc.Count!=1)return retail_msaa_desc(&r->desc)&&(!desc||(desc->Format==r->desc.Format&&desc->ViewDimension==D3D12_RTV_DIMENSION_TEXTURE2DMS));
    return !desc||(desc->Format==r->desc.Format&&desc->ViewDimension==D3D12_RTV_DIMENSION_TEXTURE2D&&desc->Texture2D.MipSlice==0&&desc->Texture2D.PlaneSlice==0);
}
static void WINAPI create_rtv(Device *d,Resource *r,const D3D12_RENDER_TARGET_VIEW_DESC *desc,D3D12_CPU_DESCRIPTOR_HANDLE handle){
    Descriptor *slot=descriptor_span(d,D3D12_DESCRIPTOR_HEAP_TYPE_RTV,handle.ptr,1);
    if(!slot||!child(r?&r->obj:NULL,d,RES)||!texture_rtv_compatible(r,desc))fatal("unsupported RTV descriptor");
    store_descriptor(slot,(Descriptor){.resource=r,.kind=VIEW_RTV});
}
static void WINAPI create_dsv(Device *d,Resource *r,const D3D12_DEPTH_STENCIL_VIEW_DESC *desc,D3D12_CPU_DESCRIPTOR_HANDLE handle){
    Descriptor *slot=descriptor_span(d,D3D12_DESCRIPTOR_HEAP_TYPE_DSV,handle.ptr,1);
    if(!slot||!child(r?&r->obj:NULL,d,RES)||!retail_depth_desc(&r->desc))fatal("unsupported DSV resource");
    DXGI_FORMAT format=retail_depth_format(r->desc.Format);
    D3D12_DEPTH_STENCIL_VIEW_DESC view={.Format=format,.ViewDimension=r->desc.SampleDesc.Count==1?D3D12_DSV_DIMENSION_TEXTURE2D:D3D12_DSV_DIMENSION_TEXTURE2DMS};
    if(desc)view=*desc;
    if(view.Format!=format||view.ViewDimension!=(r->desc.SampleDesc.Count==1?D3D12_DSV_DIMENSION_TEXTURE2D:D3D12_DSV_DIMENSION_TEXTURE2DMS)||
       (view.ViewDimension==D3D12_DSV_DIMENSION_TEXTURE2D&&view.Texture2D.MipSlice)||((unsigned)view.Flags&~3u)||
       ((view.Flags&D3D12_DSV_FLAG_READ_ONLY_STENCIL)&&format!=DXGI_FORMAT_D32_FLOAT_S8X24_UINT&&format!=DXGI_FORMAT_D24_UNORM_S8_UINT))fatal("unsupported DSV profile");
    Descriptor v={.resource=r,.kind=VIEW_DSV};v.data.dsv=view;store_descriptor(slot,v);
    fprintf(stderr,"V07 DSV_CREATED format=%u samples=%u flags=%u execution_qualified=0\n",(unsigned)view.Format,r->desc.SampleDesc.Count,(unsigned)view.Flags);fflush(stderr);
}
static void WINAPI create_cbv(Device *d,const D3D12_CONSTANT_BUFFER_VIEW_DESC *desc,D3D12_CPU_DESCRIPTOR_HANDLE handle){
    Descriptor *slot=descriptor_span(d,D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,handle.ptr,1);
    if(!slot||!desc||!desc->BufferLocation||desc->BufferLocation%256||!desc->SizeInBytes||desc->SizeInBytes%256||desc->SizeInBytes>65536)fatal("unsupported CBV descriptor");
    Resource *r=wh_va_find(&d->va_index,desc->BufferLocation,desc->SizeInBytes);
    if(!r||(!r->placed&&!input_enabled(d))||r->backing||r->reserved||r->retail_addressed)fatal("invalid CBV backing");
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
static HRESULT retail_native_image_record(Device *d,Resource *r,UINT access,DXGI_FORMAT format,UINT mapping,UINT kind,UINT base,UINT count,UINT mip,UINT levels,uint32_t record[8]);
static void WINAPI create_srv(Device *d,Resource *r,const D3D12_SHADER_RESOURCE_VIEW_DESC *desc,D3D12_CPU_DESCRIPTOR_HANDLE handle){
    Descriptor *slot=descriptor_span(d,D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,handle.ptr,1);
    if(slot&&child(r?&r->obj:NULL,d,RES)&&r->sparse_texture){
        UINT kind=9,base=0,count=1,mip=0,levels=r->desc.MipLevels;
        DXGI_FORMAT format=r->desc.Format;UINT mapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING;
        if(!desc){if(r->desc.DepthOrArraySize>1){kind=13;count=r->desc.DepthOrArraySize;}}
        else{
            format=desc->Format;mapping=desc->Shader4ComponentMapping;
            if(desc->ViewDimension==D3D12_SRV_DIMENSION_TEXTURE2D&&!desc->Texture2D.PlaneSlice&&desc->Texture2D.ResourceMinLODClamp==0){
                mip=desc->Texture2D.MostDetailedMip;levels=desc->Texture2D.MipLevels;
            }else if(desc->ViewDimension==D3D12_SRV_DIMENSION_TEXTURE2DARRAY&&!desc->Texture2DArray.PlaneSlice&&desc->Texture2DArray.ResourceMinLODClamp==0){
                kind=13;base=desc->Texture2DArray.FirstArraySlice;count=desc->Texture2DArray.ArraySize;
                mip=desc->Texture2DArray.MostDetailedMip;levels=desc->Texture2DArray.MipLevels;
            }else fatal("unsupported reserved texture SRV");
        }
        if(levels==UINT32_MAX&&mip<r->desc.MipLevels)levels=r->desc.MipLevels-mip;
        Descriptor v={.resource=r,.kind=VIEW_NATIVE_SRV};
        if(FAILED(retail_native_image_record(d,r,1,format,mapping,kind,base,count,mip,levels,v.data.native_key)))fatal("reserved texture SRV failed");
        store_descriptor(slot,v);return;
    }
    if(slot&&child(r?&r->obj:NULL,d,RES)&&texture_float_plane(&r->desc)&&getenv("WORMHOLE_NATIVE_RETAIL_COMPUTE")&&
       desc&&desc->ViewDimension==D3D12_SRV_DIMENSION_TEXTURE2D&&desc->Format==r->desc.Format&&
       desc->Shader4ComponentMapping==D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING&&!desc->Texture2D.MostDetailedMip&&
       (desc->Texture2D.MipLevels==1||desc->Texture2D.MipLevels==UINT32_MAX)&&!desc->Texture2D.PlaneSlice&&desc->Texture2D.ResourceMinLODClamp==0){
        Descriptor v={.resource=r,.kind=VIEW_NATIVE_SRV};
        if(FAILED(retail_native_image_record(d,r,1,desc->Format,desc->Shader4ComponentMapping,9,0,1,0,1,v.data.native_key)))fatal("native typed SRV creation failed");
        store_descriptor(slot,v);return;
    }
    if(input_enabled(d)&&slot&&child(r?&r->obj:NULL,d,RES)&&texture_native_plane(&r->desc)&&
       r->desc.Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D&&r->desc.MipLevels==1&&r->desc.DepthOrArraySize==1&&r->desc.SampleDesc.Count==1&&
       !(r->desc.Flags&D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE)&&desc&&desc->ViewDimension==D3D12_SRV_DIMENSION_TEXTURE2D&&
       desc->Format==r->desc.Format&&desc->Shader4ComponentMapping==D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING&&!desc->Texture2D.MostDetailedMip&&
       (desc->Texture2D.MipLevels==1||desc->Texture2D.MipLevels==UINT32_MAX)&&!desc->Texture2D.PlaneSlice&&desc->Texture2D.ResourceMinLODClamp==0){
        Descriptor v={.resource=r,.kind=VIEW_SRV};v.data.srv=*desc;store_descriptor(slot,v);return;
    }
    if(!slot||!child(r?&r->obj:NULL,d,RES)||!desc||desc->ViewDimension!=D3D12_SRV_DIMENSION_BUFFER||
       desc->Shader4ComponentMapping!=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING||
       (desc->Buffer.Flags!=D3D12_BUFFER_SRV_FLAG_NONE&&desc->Buffer.Flags!=D3D12_BUFFER_SRV_FLAG_RAW)||
       !buffer_view_range(r,desc->Buffer.FirstElement,desc->Buffer.NumElements,desc->Buffer.StructureByteStride,desc->Buffer.Flags==D3D12_BUFFER_SRV_FLAG_RAW,desc->Format))fatal("unsupported buffer SRV");
    Descriptor view={.resource=r,.kind=VIEW_SRV};view.data.srv=*desc;store_descriptor(slot,view);
}
static void WINAPI create_uav(Device *d,Resource *r,Resource *counter,const D3D12_UNORDERED_ACCESS_VIEW_DESC *desc,D3D12_CPU_DESCRIPTOR_HANDLE handle){
    Descriptor *slot=descriptor_span(d,D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,handle.ptr,1);
    if(slot&&child(r?&r->obj:NULL,d,RES)&&texture_float_plane(&r->desc)&&getenv("WORMHOLE_NATIVE_RETAIL_COMPUTE")&&
       !counter&&desc&&desc->ViewDimension==D3D12_UAV_DIMENSION_TEXTURE2D&&desc->Format==r->desc.Format&&!desc->Texture2D.MipSlice&&!desc->Texture2D.PlaneSlice){
        Descriptor v={.resource=r,.kind=VIEW_NATIVE_UAV};
        if(FAILED(retail_native_image_record(d,r,2,desc->Format,D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,9,0,1,0,1,v.data.native_key)))fatal("native typed UAV creation failed");
        store_descriptor(slot,v);return;
    }
    /* Graphics uses the exact native whole-image view for typed 2D UAVs.
     * Retain the registered compute descriptor path above unchanged. */
    if(input_enabled(d)&&slot&&child(r?&r->obj:NULL,d,RES)&&texture_native_plane(&r->desc)&&
       (r->desc.Flags&D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)&&
       !counter&&desc&&desc->ViewDimension==D3D12_UAV_DIMENSION_TEXTURE2D&&
       desc->Format==r->desc.Format&&!desc->Texture2D.MipSlice&&!desc->Texture2D.PlaneSlice){
        Descriptor v={.resource=r,.kind=VIEW_UAV};v.data.uav=*desc;store_descriptor(slot,v);return;
    }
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
        if(dst[0].ptr>src[0].ptr&&dst[0].ptr-src[0].ptr<dn*WH_DESCRIPTOR_STRIDE){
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
    int copy=l->allocator->type==D3D12_COMMAND_LIST_TYPE_COPY&&words[0]!=1&&words[0]!=3&&words[0]!=6&&words[0]!=7&&words[0]!=12&&words[0]!=WH_INPUT_IMAGE_OP&&words[0]!=WH_DEPTH_CLEAR_OP;
    /* Compute lists can transfer and transition the same qualified native
     * float planes. No render, depth, graphics resolve or external backing. */
    const UINT compute_states=D3D12_RESOURCE_STATE_COPY_SOURCE|D3D12_RESOURCE_STATE_COPY_DEST|
        D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE|D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
    int compute=l->allocator->type==D3D12_COMMAND_LIST_TYPE_COMPUTE&&l->obj.parent->compute_enabled&&
        getenv("WORMHOLE_NATIVE_RETAIL_COMPUTE")&&texture_float_plane(&image->desc)&&
        !image->backing&&!image->xg_addressed&&!image->attachment_addressed&&!image->retail_addressed&&
        (!buffer||(!buffer->backing&&!buffer->xg_addressed&&!buffer->attachment_addressed&&!buffer->retail_addressed))&&
        (words[0]==0||words[0]==2||words[0]==4||words[0]==5)&&
        !((before|after)&~compute_states);
    /* Reserved textures use native transfer and compute-readable states.
     * The queue submission path segments their transfer RPC in order. */
    if(l->allocator->type==D3D12_COMMAND_LIST_TYPE_COMPUTE&&l->obj.parent->compute_enabled&&
       ((image->sparse_texture&&(words[0]==0||words[0]==WH_SPARSE_TEXTURE_COPY_OP||words[0]==WH_SPARSE_IMAGE_COPY_OP))||
        (buffer&&buffer->sparse_texture&&words[0]==WH_SPARSE_IMAGE_COPY_OP))&&
       !((before|after)&~(D3D12_RESOURCE_STATE_COPY_SOURCE|D3D12_RESOURCE_STATE_COPY_DEST|
           D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE)))compute=1;
    if(l->phase!=OPEN||FAILED(l->error)||(!direct&&!copy&&!compute)||l->image_count>=64||l->ordered_count>=192){l->error=E_NOTIMPL;return 0;}
    if(words[0]&&((image->attachment_addressed&&!addressed_attachment_execution(image))||
        (buffer&&buffer->attachment_addressed&&!addressed_attachment_execution(buffer)))){l->error=E_INVALIDARG;return 0;}
    l->ordered[l->ordered_count++]=(uint8_t)(128+l->image_count);
    ImageOp *op=&l->images[l->image_count++];op->image=image;op->buffer=buffer;op->pipeline=NULL;op->input=NULL;memset(&op->graphics,0,sizeof(op->graphics));memcpy(op->words,words,48);op->before=before;op->after=after;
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
/* Xbox list slots 28/29/30, independently reviewed against the pinned
 * upstream ABI. Timestamp EndQuery writes a tick; BeginQuery is invalid.
 * Direct/compute lists; external destinations use staged writeback. */
static int timestamp_heap_range(List *l,NativeQueryHeap *heap,D3D12_QUERY_TYPE kind,UINT first,UINT count){
    if(!child(heap?&heap->obj:NULL,l->obj.parent,QUERYHEAP)||!count||
       first>=heap->desc.Count||count>heap->desc.Count-first){l->error=E_INVALIDARG;return 0;}
    if(kind!=D3D12_QUERY_TYPE_TIMESTAMP||heap->desc.Type!=D3D12_QUERY_HEAP_TYPE_TIMESTAMP){
        l->error=E_NOTIMPL;return 0;
    }
    return 1;
}
static int timestamp_recording(List *l){
    return state_recording(l,l->allocator->type==D3D12_COMMAND_LIST_TYPE_COMPUTE);
}
static void timestamp_append(List *l,NativeQueryHeap *heap,Resource *dst,UINT first,UINT count,uint64_t offset){
    if(l->timestamp_count>=WH_TIMESTAMP_OPS||l->ordered_count>=sizeof(l->ordered)){l->error=E_INVALIDARG;return;}
    addref(&heap->obj);if(dst)addref(&dst->obj);
    l->ordered[l->ordered_count++]=(uint8_t)(ORDER_TIMESTAMP_FIRST+l->timestamp_count);
    l->timestamps[l->timestamp_count++]=(TimestampOp){heap,dst,offset,first,count,0};
}
static void WINAPI begin_query(List *l,NativeQueryHeap *heap,D3D12_QUERY_TYPE kind,UINT index){
    if(!timestamp_recording(l))return;
    if(!child(heap?&heap->obj:NULL,l->obj.parent,QUERYHEAP)||index>=heap->desc.Count){l->error=E_INVALIDARG;return;}
    l->error=kind==D3D12_QUERY_TYPE_TIMESTAMP?E_INVALIDARG:E_NOTIMPL;
}
static void WINAPI end_query(List *l,NativeQueryHeap *heap,D3D12_QUERY_TYPE kind,UINT index){
    if(!timestamp_recording(l)||!timestamp_heap_range(l,heap,kind,index,1))return;
    timestamp_append(l,heap,NULL,index,1,0);
}
static int timestamp_destination(List *l,Resource *dst,uint64_t offset,UINT count,int direct_address){
    if(!child(dst?&dst->obj:NULL,l->obj.parent,RES)||dst->desc.Dimension!=D3D12_RESOURCE_DIMENSION_BUFFER||
       !count||dst->reserved||dst->mapped||!resource_resident(dst)||offset%8||!range(dst,offset,(uint64_t)count*8))return 0;
    if(dst->state!=D3D12_RESOURCE_STATE_COPY_DEST&&
       !(direct_address&&(dst->va||dst->retail_addressed)&&dst->state==D3D12_RESOURCE_STATE_COMMON))return 0;
    if(!dst->backing)return !dst->retail_addressed;
    /* Only the reviewed staged-writeback profile. Retire on the native
     * queue before publishing an exact range into acquired guest backing. */
    return l->obj.parent->xmem_writeback&&backing_live(dst)&&
        (!dst->retail_addressed||((dst->guest_va+offset)%8==0&&
                                  (uint64_t)count*8<=(WH_MAX_RUNS-1)*WH_PAGE));
}
static void WINAPI resolve_query(List *l,NativeQueryHeap *heap,D3D12_QUERY_TYPE kind,UINT first,UINT count,Resource *dst,uint64_t offset){
    if(!timestamp_recording(l)||!timestamp_heap_range(l,heap,kind,first,count))return;
    if(!timestamp_destination(l,dst,offset,count,0)){l->error=E_INVALIDARG;return;}
    timestamp_append(l,heap,dst,first,count,offset);
}
static void WINAPI retail_cache_barrier(List *l,UINT cache,UINT engines,uint64_t address,uint64_t bytes){
    (void)cache;(void)engines;
    if (!state_recording(l,l->allocator->type==D3D12_COMMAND_LIST_TYPE_COMPUTE))return;
    if (bytes>UINT64_MAX-address || l->ordered_count==sizeof(l->ordered)){
        l->error=E_INVALIDARG;return;
    }
    l->ordered[l->ordered_count++]=ORDER_GLOBAL_BARRIER;
    l->barrier_count++;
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
    if(next[0]!=l->bound_heaps[0]||next[1]!=l->bound_heaps[1])memset(l->graphics_tables,0,sizeof(l->graphics_tables));
    if(next[0]!=l->bound_heaps[0]&&l->compute_root&&l->compute_root->metadata_only)l->args.table_handle=0;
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
static void WINAPI bind_graphics_table(List *l,UINT index,D3D12_GPU_DESCRIPTOR_HANDLE handle){
    if(!graphics_recording(l))return;
    unsigned kinds[32],types[32];
    int count=wh_raster_root_recording_profile(l->root,kinds,NULL,NULL,types,0),raw=0;
    if(count<0){count=wh_raster_root_recording_profile(l->root,kinds,NULL,NULL,types,1);raw=count>=0;}
    if(!input_enabled(l->obj.parent)||count<0||index>=(UINT)count||kinds[index]!=0||types[index]>1){l->error=E_INVALIDARG;return;}
    Heap *h=l->bound_heaps[types[index]];uint64_t base=h?gpu_handle(h):0;
    int valid=base&&(raw||!h->free_arena)&&handle.ptr>=base&&(handle.ptr-base)%WH_DESCRIPTOR_STRIDE==0&&
        (handle.ptr-base)/WH_DESCRIPTOR_STRIDE<h->desc.NumDescriptors;
    if(!valid){l->error=E_INVALIDARG;return;}
    l->graphics_tables[index]=handle.ptr;
}
static void WINAPI clear_command_state(List *l,Pipeline *p){
    int compute=l->allocator->type==D3D12_COMMAND_LIST_TYPE_COMPUTE;
    if(!state_recording(l,compute))return;
    if(p&&(!child(&p->obj,l->obj.parent,PIPELINE)||(compute&&!p->compute))){
        l->error=E_INVALIDARG;return;
    }
    /* Retain before clearing: the initial pipeline can also be the
       currently bound pipeline with no other surviving reference. */
    if(p)addref(&p->obj);
    clear_list_bindings(l);
    l->pipeline=p;
}
static void WINAPI bind_pipeline(List *l,Pipeline *p){
    if(!child(p?&p->obj:NULL,l->obj.parent,PIPELINE)){l->error=E_INVALIDARG;return;}
    if(!state_recording(l,p->compute))return;
    addref(&p->obj);if(l->pipeline)release(&l->pipeline->obj);l->pipeline=p;
}
static void WINAPI bind_root(List *l,Root *r){
    if(!graphics_recording(l))return;
    if(!child(r?&r->obj:NULL,l->obj.parent,ROOT)||((r->metadata_only||r->compute)&&!wh_retail_raster_candidate(r)&&
        wh_raster_root_recording_profile(r,NULL,NULL,NULL,NULL,1)<0)){l->error=E_INVALIDARG;return;}
    addref(&r->obj);if(l->root!=r){clear_graphics_args(&l->graphics);memset(l->graphics_tables,0,sizeof(l->graphics_tables));}
    if(l->root)release(&l->root->obj);l->root=r;l->mask=0;
}
static void WINAPI bind_compute_root(List *l,Root *r){
    if(!state_recording(l,1))return;
    if(!child(r?&r->obj:NULL,l->obj.parent,ROOT)||!r->compute||(r->metadata_only&&!getenv("WORMHOLE_NATIVE_RETAIL_COMPUTE"))){l->error=E_INVALIDARG;return;}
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
    if(l->compute_root&&l->compute_root->metadata_only&&getenv("WORMHOLE_NATIVE_RETAIL_COMPUTE")){
        if(!state_recording(l,1))return;
        Heap *h=l->bound_heaps[0];uint64_t base=h?gpu_handle(h):0;
        if(index||!base||handle.ptr<base||(handle.ptr-base)%WH_DESCRIPTOR_STRIDE||
           (handle.ptr-base)/WH_DESCRIPTOR_STRIDE>=h->desc.NumDescriptors){l->error=E_INVALIDARG;return;}
        l->args.table_handle=handle.ptr;return;
    }
    if(!l->obj.parent->buffer_tables){unimplemented_table(l,index,handle);return;}
    if(!state_recording(l,1))return;
    unsigned start=0,count=0;Heap *h=l->bound_heaps[0];
    if(!inline_param(l,index,0,&start,&count)||count!=1||!h||
       handle.ptr<gpu_handle(h)||(handle.ptr-gpu_handle(h))%WH_DESCRIPTOR_STRIDE||
       (handle.ptr-gpu_handle(h))/WH_DESCRIPTOR_STRIDE>=h->desc.NumDescriptors){l->error=E_INVALIDARG;return;}
    l->args.table_handle=handle.ptr;l->args.mask|=1u<<start;
}
static HRESULT capture_compute_table(List *l,Resource **snapshot,Resource **backing){
    Heap *h=l->bound_heaps[0];uint64_t handle=l->args.table_handle;
    if(!h||handle<gpu_handle(h)||(handle-gpu_handle(h))%WH_DESCRIPTOR_STRIDE||
       (handle-gpu_handle(h))/WH_DESCRIPTOR_STRIDE>=h->desc.NumDescriptors)return E_INVALIDARG;
    if(h->free_arena)return E_NOTIMPL;
    Descriptor *v=&h->slots[(handle-gpu_handle(h))/WH_DESCRIPTOR_STRIDE];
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
/* Retain an unambiguous owner of a retail-addressed buffer while the
 * index lock is held. Do not resurrect a resource whose final Release won. */
static Resource *retain_addressed_buffer(Device *d,uint64_t address,uint64_t bytes,uint64_t *offset,int *ambiguous){
    if(!bytes||bytes>UINT64_MAX-address){*ambiguous=1;return NULL;}
    Resource *found=NULL;AcquireSRWLockShared(&d->addressed_lock);
    for(Resource *r=d->addressed_buffers;r;r=r->addressed_next){
        if(address<r->guest_va+r->desc.Width&&r->guest_va<address+bytes){
            if(found||address<r->guest_va||!range(r,address-r->guest_va,bytes)){
                *ambiguous=1;found=NULL;break;
            }
            found=r;
        }
    }
    if(found){
        LONG refs=InterlockedCompareExchange(&found->obj.refs,0,0);
        while(refs>0&&refs<LONG_MAX){LONG old=InterlockedCompareExchange(&found->obj.refs,refs+1,refs);if(old==refs)break;refs=old;}
        if(refs<=0||refs==LONG_MAX){*ambiguous=1;found=NULL;}else *offset=address-found->guest_va;
    }
    ReleaseSRWLockShared(&d->addressed_lock);return found;
}
/* Resolve one complete buffer interval. Native index access retains the
 * provider's existing externally serialized mutation/retention contract.
 * Addressed resources are retained under addressed_lock. Unknown ranges
 * remain distinct from conflicts, so raw XMem fallback never hides one. */
static Resource *retain_gpu_buffer(Device *d,uint64_t address,uint64_t bytes,
    uint64_t *offset,int *ambiguous){
    *offset=0;*ambiguous=0;
    if(!address||!bytes||bytes>UINT64_MAX-address){*ambiguous=1;return NULL;}
    Resource *native=wh_va_find(&d->va_index,address,bytes);
    int native_overlap=wh_va_overlaps(&d->va_index,address,bytes);
    Resource *external=retain_addressed_buffer(d,address,bytes,offset,ambiguous);
    if(*ambiguous||(native_overlap&&!native)||(native_overlap&&external)){
        if(external)release(&external->obj);
        *ambiguous=1;return NULL;
    }
    if(native){addref(&native->obj);*offset=address-native->va;return native;}
    return external;
}
/* Xbox slot 72: exact timestamp packet (arg=flags=0, mode=1).
 * Native addresses are borrowed under the same external serialization
 * contract as compute_view. Retain external mappings under the index
 * lock and reject ambiguous ownership. External writes are staged.
 * One lazily allocated pool per recording; each packet is an ordered
 * EndQuery/Resolve pair. The list and deferred snapshots own the pool. */
/* A null query heap tags a DWORD write; first holds the exact payload.
 * Use the same ordered record ownership and deferred snapshot storage. */
static uint64_t ordered_write_bytes(const TimestampOp *op){return op->heap?(uint64_t)op->count*8:4;}
static unsigned ordered_write_kind(const TimestampOp *op){
    return !op->heap?WIRE_DWORD_WRITE:op->dst?WIRE_TIMESTAMP_RESOLVE:WIRE_TIMESTAMP_WRITE;
}
static void encode_ordered_write(uint8_t *p,const TimestampOp *op){
    wh_put64(p,ordered_write_kind(op));
    if(!op->heap){wh_put64(p+8,op->dst->id);wh_put64(p+16,op->offset);wh_put64(p+24,op->first);return;}
    wh_put64(p+8,op->heap->id);wh_put64(p+16,op->first);
    if(op->dst){wh_put64(p+24,op->count);wh_put64(p+32,op->dst->id);wh_put64(p+40,op->offset);}
}
static int dword_destination(List *l,Resource *dst,uint64_t offset){
    if(!child(dst?&dst->obj:NULL,l->obj.parent,RES)||dst->desc.Dimension!=D3D12_RESOURCE_DIMENSION_BUFFER||
       dst->reserved||dst->mapped||!resource_resident(dst)||offset%4||!range(dst,offset,4))return 0;
    if(dst->state!=D3D12_RESOURCE_STATE_COPY_DEST&&
       !((dst->va||dst->retail_addressed)&&dst->state==D3D12_RESOURCE_STATE_COMMON))return 0;
    return !dst->backing?!dst->retail_addressed:
        l->obj.parent->xmem_writeback&&backing_live(dst)&&(dst->guest_va+offset)%4==0;
}
/* For a raw XMem address, create a private page mirror only after an
 * authoritative dense access lease succeeds. No VirtualQuery-only fallback.
 * Hold the mapping watch until the last list/snapshot reference retires. */
static HRESULT dword_arena_create_locked(Device *d,uint64_t base,Resource **out){
    *out=NULL;
    if(!d->xmem_access||!d->xmem_writeback||!base||base%WH_PAGE||base>UINT64_MAX-WH_PAGE)return E_NOTIMPL;
    HRESULT setup=ensure_xmem_subscription(d);if(FAILED(setup))return setup;
    Resource *r=calloc(1,sizeof(*r));if(!r)return E_OUTOFMEMORY;
    r->backing=calloc(1,sizeof(*r->backing));if(!r->backing){free(r);return E_OUTOFMEMORY;}
    HRESULT hr=wh_mapping_attach(&r->mapping,base,WH_PAGE);
    WhBacking lease={0};
    if(SUCCEEDED(hr)){
        hr=wh_access_acquire(base,WH_PAGE,&lease);
        if(hr==HRESULT_FROM_WIN32(ERROR_NOT_FOUND))
            hr=wh_virtual_dword_acquire(base,WH_PAGE,&r->virtual_dword);
    }
    if(SUCCEEDED(hr)&&(!wh_mapping_live(&r->mapping)||
       (!r->virtual_dword.module&&(!lease.module||!GetProcAddress(lease.module,"TuxBoxNotePhysicalWrite")||
        lease.count!=1||!writable_run(lease.runs[0].address,WH_PAGE)))))hr=E_ACCESSDENIED;
    wh_backing_release(&lease);
    uint8_t b[8],result[8];wh_put64(b,WH_PAGE);
    if(SUCCEEDED(hr))hr=status(wh_rpc_call(&d->rpc,10,b,8,result,8));
    if(FAILED(hr)){wh_mapping_detach(&r->mapping);
        if(FAILED(wh_virtual_dword_release(&r->virtual_dword)))fatal("virtual DWORD acquisition rollback failed");
        free(r->backing);free(r);return hr;}
    init_obj(&r->obj,res_vt,RES,d);r->id=wh_get64(result);
    r->desc.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER;r->desc.Width=WH_PAGE;
    r->desc.Height=1;r->desc.DepthOrArraySize=1;r->desc.MipLevels=1;
    r->desc.SampleDesc.Count=1;r->desc.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
    r->heap.Type=D3D12_HEAP_TYPE_READBACK;r->state=D3D12_RESOURCE_STATE_COPY_DEST;
    r->dword_arena=1;r->guest_va=base;r->backing->base=base;r->backing->bytes=WH_PAGE;
    if(!r->virtual_dword.module)for(unsigned i=0;i<64;i++){
        PagePool *pool=&d->pools[i];
        if(pool->token&&base>=pool->base&&pool->bytes>=WH_PAGE&&base-pool->base<=pool->bytes-WH_PAGE){r->pool=pool->token;break;}
    }
    r->dword_next=d->dword_mirrors;d->dword_mirrors=r;d->dword_mirror_count++;
    *out=r;return S_OK;
}
static HRESULT dword_arena_mirror(Device *d,uint64_t base,Resource **out){
    *out=NULL;HRESULT hr=E_FAIL;
    AcquireSRWLockExclusive(&dword_mirror_lock);
    for(Resource *r=d->dword_mirrors;r;r=r->dword_next){
        if(r->guest_va!=base)continue;
        /* Never resurrect zero-reference objects. A retiring mapping
         * cannot be replaced until its last recorded owner releases it. */
        if(!backing_live(r))goto done;
        LONG refs=InterlockedCompareExchange(&r->obj.refs,0,0);
        while(refs>0&&refs<LONG_MAX){
            LONG old=InterlockedCompareExchange(&r->obj.refs,refs+1,refs);
            if(old==refs){*out=r;hr=S_OK;goto done;}
            refs=old;
        }
        goto done;
    }
    hr=d->dword_mirror_count>=WH_DWORD_MIRROR_LIMIT?E_OUTOFMEMORY:dword_arena_create_locked(d,base,out);
done:
    ReleaseSRWLockExclusive(&dword_mirror_lock);return hr;
}
static void WINAPI dword_at(List *l,uint64_t address,UINT value,UINT flags,UINT mode){
    if(!timestamp_recording(l))return;
    if(flags||mode||!address||address%4||address>UINT64_MAX-4||
       l->timestamp_count>=WH_TIMESTAMP_OPS||l->ordered_count>=sizeof(l->ordered)){
        l->error=E_INVALIDARG;return;
    }
    Device *d=l->obj.parent;uint64_t offset=0;int ambiguous=0;
    Resource *dst=retain_gpu_buffer(d,address,4,&offset,&ambiguous);
    const char *domain="unknown";
    if(ambiguous){l->error=E_INVALIDARG;return;}
    if(dst)domain=dst->retail_addressed?"addressed":"native";
    else{
        uint64_t base=address&~(WH_PAGE-1);
        HRESULT hr=dword_arena_mirror(d,base,&dst);
        if(FAILED(hr)){fprintf(stderr,"V07 DWORD_WRITE_REJECT domain=unknown hr=%08lx\n",(unsigned long)hr);
            l->error=hr;return;}
        offset=address-base;domain=dst->virtual_dword.module?"xmem-virtual":"xmem-arena";
    }
    if(!dword_destination(l,dst,offset)){
        release(&dst->obj);l->error=E_INVALIDARG;return;
    }
    l->ordered[l->ordered_count++]=(uint8_t)(ORDER_TIMESTAMP_FIRST+l->timestamp_count);
    l->timestamps[l->timestamp_count++]=(TimestampOp){NULL,dst,offset,value,1,1};
    static volatile LONG reports;
    if(InterlockedIncrement(&reports)<=32)fprintf(stderr,"V07 DWORD_WRITE_RECORDED domain=%s type=%u\n",domain,(unsigned)l->allocator->type);
}
/* V07 initial slot 74 subset: observed unsigned GE comparison=7,
 * flags=1, and an authoritative private virtual XMem lease. Recording
 * never samples the counter. Unsatisfied waits are fail-closed at execution
 * until asynchronous memory-wait scheduling is implemented. */
static int wait64_live(const List *l){
    Resource *r=l->wait64_resource;
    return r&&r->obj.parent==l->obj.parent&&r->dword_arena&&r->virtual_dword.module&&
        r->virtual_dword.cookie&&r->virtual_dword.base==r->guest_va&&
        r->virtual_dword.bytes==WH_PAGE&&!(l->wait64_offset&7)&&
        l->wait64_offset<=WH_PAGE-8&&l->wait64_position<=l->ordered_count&&backing_live(r);
}
static void WINAPI wait64_at(List *l,uint64_t address,UINT comparison,uint64_t reference,UINT flags){
    if(!timestamp_recording(l))return;
    if(comparison!=7||flags!=1||l->wait64_resource){l->error=E_NOTIMPL;return;}
    if(!address||(address&7)||address>UINT64_MAX-8){l->error=E_INVALIDARG;return;}
    Device *d=l->obj.parent;uint64_t offset=0;int ambiguous=0;
    Resource *known=retain_gpu_buffer(d,address,8,&offset,&ambiguous);
    int known_buffer=known!=NULL;
    if(known)release(&known->obj);
    if(known_buffer||ambiguous){l->error=E_NOTIMPL;return;}
    uint64_t base=address&~(WH_PAGE-1);
    Resource *r=NULL;HRESULT hr=dword_arena_mirror(d,base,&r);
    if(FAILED(hr)){l->error=hr;return;}
    if(!r->virtual_dword.module||!backing_live(r)){
        release(&r->obj);l->error=E_NOTIMPL;return;
    }
    l->wait64_resource=r;l->wait64_offset=address-base;
    l->wait64_reference=reference;l->wait64_position=l->ordered_count;
    static volatile LONG reports;
    if(InterlockedIncrement(&reports)<=32)
        fprintf(stderr,"V07 WAIT64_RECORDED domain=xmem-virtual comparison=7 flags=1 position=%u\n",l->wait64_position);
}
static void wait64_consume(const List *l){
    if(!wait64_live(l))fatal("slot 74 virtual lease retired");
    /* Aligned AMD64 atomic acquire load from the retained, owned page.
     * The private Wine lease excludes free/decommit/protection changes.
     * No pointer supplied by an unowned allocation is read. */
    _Static_assert(__atomic_always_lock_free(8,0),"slot 74 requires atomic 64-bit load");
    uint64_t value=__atomic_load_n((const uint64_t *)(uintptr_t)
        (l->wait64_resource->virtual_dword.base+l->wait64_offset),__ATOMIC_ACQUIRE);
    if(value<l->wait64_reference){
        fprintf(stderr,"V07 WAIT64_UNSATISFIED value=%016llx reference=%016llx\n",
            (unsigned long long)value,(unsigned long long)l->wait64_reference);
        fatal("unsatisfied slot 74 scheduling unsupported");
    }
    static volatile LONG reports;
    if(InterlockedIncrement(&reports)<=32)
        fprintf(stderr,"V07 WAIT64_SATISFIED value=%016llx reference=%016llx\n",
            (unsigned long long)value,(unsigned long long)l->wait64_reference);
}
static void WINAPI timestamp_at(List *l,uint64_t address,UINT arg,UINT flags,UINT mode){
    if(!timestamp_recording(l))return;
    if(arg||flags||mode!=1||!address||address%8||
       l->timestamp_count>WH_TIMESTAMP_OPS-2||l->ordered_count>sizeof(l->ordered)-2){
        l->error=E_INVALIDARG;return;
    }
    Device *d=l->obj.parent;
    uint64_t offset=0;int ambiguous=0;
    Resource *dst=retain_gpu_buffer(d,address,8,&offset,&ambiguous);
    if(ambiguous||!dst){l->error=E_NOTIMPL;return;}
    if(!timestamp_destination(l,dst,offset,1,1)){
        release(&dst->obj);
        l->error=E_INVALIDARG;return;
    }
    if(!l->timestamp_page){
        D3D12_QUERY_HEAP_DESC desc={.Type=D3D12_QUERY_HEAP_TYPE_TIMESTAMP,.Count=WH_TIMESTAMP_OPS/2};
        void *page=NULL;
        HRESULT hr=native_create_query_heap(d,&desc,&IID_ID3D12QueryHeap,&page);
        if(FAILED(hr)){release(&dst->obj);l->error=hr;return;}
        l->timestamp_page=page;
    }
    if(l->timestamp_next>=l->timestamp_page->desc.Count){
        release(&dst->obj);
        l->error=E_INVALIDARG;return;
    }
    UINT index=l->timestamp_next++;
    timestamp_append(l,l->timestamp_page,NULL,index,1,0);
    timestamp_append(l,l->timestamp_page,dst,index,1,offset);
    l->timestamps[l->timestamp_count-1].direct_address=1;
    release(&dst->obj);
}
static void bind_graphics_address(List *l,UINT index,uint64_t address,unsigned kind){
    if(!graphics_recording(l))return;
    unsigned kinds[32];unsigned count=wh_retail_raster_roots(l->root,kinds,NULL);
    unsigned alignment=kind==2?256:4;
    if(index>=count||kinds[index]!=kind||!address||address%alignment){l->error=E_NOTIMPL;return;}
    Device *d=l->obj.parent;uint64_t offset=0;
    int ambiguous=0;Resource *r=retain_gpu_buffer(d,address,4,&offset,&ambiguous);
    if(ambiguous){l->error=E_INVALIDARG;return;}
    if(!r||r->desc.Dimension!=D3D12_RESOURCE_DIMENSION_BUFFER||r->reserved||offset>r->desc.Width||r->desc.Width-offset<4||
       (r->backing&&!r->retail_addressed)||(r->retail_addressed&&r->desc.Width-offset>8u*1024u*1024u)){
        if(r)release(&r->obj);fprintf(stderr,"V07 RETAIL_ROOT_SRV_REJECT reason=range_or_owner\n");l->error=E_NOTIMPL;return;
    }
    if(offset%alignment){release(&r->obj);l->error=E_INVALIDARG;return;}
    if(kind==4&&(!(r->desc.Flags&D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)||r->backing||r->retail_addressed||r->xg_addressed||r->attachment_addressed)){
        release(&r->obj);l->error=E_INVALIDARG;return;
    }
    if(l->graphics.views[index])release(&l->graphics.views[index]->obj);
    l->graphics.views[index]=r;l->graphics.offsets[index]=offset;
    fprintf(stderr,"V07 RETAIL_ROOT_BUFFER_BOUND parameter=%u kind=%u addressed=%d range=%llu\n",index,kind,r->retail_addressed,(unsigned long long)(r->desc.Width-offset));
    if(kind==3&&count==1)fprintf(stderr,"V07 RETAIL_ROOT_SRV_BOUND addressed=%d range=%llu\n",r->retail_addressed,(unsigned long long)(r->desc.Width-offset));
}
static void WINAPI bind_graphics_srv(List *l,UINT index,uint64_t address){bind_graphics_address(l,index,address,3);}
static void WINAPI bind_graphics_cbv(List *l,UINT index,uint64_t address){bind_graphics_address(l,index,address,2);}
static void WINAPI bind_graphics_uav(List *l,UINT index,uint64_t address){bind_graphics_address(l,index,address,4);}
static void WINAPI compute_constants(List *l,UINT index,UINT count,const void *data,UINT offset){
    if(!state_recording(l,1))return;
    if(l->compute_root&&l->compute_root->metadata_only&&getenv("WORMHOLE_NATIVE_RETAIL_COMPUTE")){
        Root *r=l->compute_root;Device *d=l->obj.parent;
        if(index>=64||!data||!count){l->error=E_INVALIDARG;return;}
        uint8_t profile[64*4];HRESULT hr=status(wh_rpc_call(&d->rpc,113,r->bytes,r->len,profile,sizeof(profile)));
        if(FAILED(hr)){l->error=hr;return;}
        unsigned start=0,total=0,n=wh_get32(profile+4*index);
        for(unsigned i=0;i<64;i++){
            unsigned words=wh_get32(profile+4*i);
            if(words>64-total){l->error=E_INVALIDARG;return;}
            if(i<index)start+=words;
            total+=words;
        }
        if(!n||offset>n||count>n-offset){l->error=E_INVALIDARG;return;}
        memcpy(l->args.retail_values+start+offset,data,count*4);
        for(unsigned i=0;i<count;i++)l->args.retail_mask|=UINT64_C(1)<<(start+offset+i);
        return;
    }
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
/* Materialize only the slots requested by the compiler-correlated host
 * plan. Raw retail records may be copied inline; exact host key lookup
 * authenticates their resource/view identity. Base heaps use typed slots.
 * Descriptor writes/recording obey external synchronization. */
static HRESULT capture_typed_dispatch(List *l,UINT x,UINT y,UINT z,TypedDispatch **out){
    *out=NULL;Device *d=l->obj.parent;Heap *h=l->bound_heaps[0];
    if(!x||!y||!z||x>65535||y>65535||z>65535||!root_equal(l->pipeline->root,l->compute_root)||!h||!l->args.table_handle)return E_INVALIDARG;
    uint64_t base=gpu_handle(h),handle=l->args.table_handle;
    if(!base||handle<base||(handle-base)%WH_DESCRIPTOR_STRIDE)return E_INVALIDARG;
    uint8_t input[8+32*32]={0},masks[20],result[8];
    wh_put64(input,l->pipeline->id);
    HRESULT hr=status(wh_rpc_call(&d->rpc,115,input,8,masks,sizeof(masks)));
    if(FAILED(hr))return hr;
    uint64_t required_constants=wh_get64(masks+12);
    if(l->args.retail_mask!=required_constants)return E_INVALIDARG;
    uint32_t reads=wh_get32(masks),writes=wh_get32(masks+4),uniforms=wh_get32(masks+8),active=reads|writes|uniforms;
    if(!active||(reads&writes)||((reads|writes)&uniforms))return E_NOTIMPL;
    /* Xbox physical CBV records require separate guest-address/backing
     * qualification. The existing native base descriptors have exact owners. */
    if(h->free_arena&&uniforms)return E_NOTIMPL;
    unsigned slots=0;for(uint32_t n=active;n;n>>=1)slots++;
    uint64_t first=(handle-base)/WH_DESCRIPTOR_STRIDE;
    if(first>=h->desc.NumDescriptors||slots>h->desc.NumDescriptors-first)return E_INVALIDARG;
    TypedDispatch *t=calloc(1,sizeof(*t));if(!t)return E_OUTOFMEMORY;
    t->refs=1;t->device=d;t->read_mask=reads;t->write_mask=writes;t->uniform_mask=uniforms;t->groups[0]=x;t->groups[1]=y;t->groups[2]=z;
    AcquireSRWLockShared(&d->heap_lock);
    if(h->free_arena)memcpy(input+8,(const void *)(uintptr_t)handle,slots*WH_DESCRIPTOR_STRIDE);
    else for(unsigned k=0;k<slots;k++)if(active&(1u<<k)){
        Descriptor *v=&h->slots[first+k];
        if(uniforms&(1u<<k)){
            Resource *r=v->resource;
            if(v->kind!=VIEW_CBV||!r||!r->va||!r->placed||r->backing||r->mapped||
               r->retail_addressed||r->reserved||!resource_resident(r)||
               r->desc.Dimension!=D3D12_RESOURCE_DIMENSION_BUFFER||v->data.cbv.BufferLocation<r->va){hr=E_INVALIDARG;break;}
            uint64_t offset=v->data.cbv.BufferLocation-r->va,bytes=v->data.cbv.SizeInBytes;
            if(offset%256||!bytes||bytes%256||bytes>65536||!range(r,offset,bytes)){hr=E_INVALIDARG;break;}
            uint8_t *key=input+8+k*32;wh_put64(key,r->id);wh_put64(key+8,offset);wh_put64(key+16,bytes);wh_put32(key+24,0x57484342);
            addref(&r->obj);t->images[k]=r;
        }else{
            if(v->kind!=((writes&(1u<<k))?VIEW_NATIVE_UAV:VIEW_NATIVE_SRV)){hr=E_INVALIDARG;break;}
            memcpy(input+8+k*32,v->data.native_key,32);
        }
    }
    ReleaseSRWLockShared(&d->heap_lock);
    for(unsigned k=0;SUCCEEDED(hr)&&k<slots;k++)if((reads|writes)&(1u<<k)){
        Resource *r=retain_native_view_owner(d,wh_get32(input+8+k*32));
        if(!r){hr=E_INVALIDARG;break;}
        t->images[k]=r;
        if(!image_dimension(r->desc.Dimension)||r->mapped||r->backing||r->retail_addressed||r->xg_addressed||r->attachment_addressed||!resource_resident(r))hr=E_NOTIMPL;
    }
    if(SUCCEEDED(hr)){
        if(required_constants){
            uint8_t packet[272+32*32]={0};
            wh_put64(packet,l->pipeline->id);wh_put64(packet+8,l->args.retail_mask);
            for(unsigned k=0;k<64;k++)wh_put32(packet+16+4*k,l->args.retail_values[k]);
            memcpy(packet+272,input+8,slots*32);
            hr=status(wh_rpc_call(&d->rpc,114,packet,272+slots*32,result,8));
        }else hr=status(wh_rpc_call(&d->rpc,80,input,8+slots*32,result,8));
        if(SUCCEEDED(hr)){t->id=wh_get64(result);if(!t->id)hr=E_FAIL;}
    }
    if(FAILED(hr)){typed_release(t);return hr;}
    *out=t;return S_OK;
}
static void WINAPI dispatch_compute(List *l,UINT x,UINT y,UINT z){
    if(!state_recording(l,1))return;
    if(l->pipeline&&l->pipeline->retail_compute){
        if(l->dispatch_count>=64||l->ordered_count>=sizeof(l->ordered)){l->error=E_INVALIDARG;return;}
        if(!reserve_dispatch(l)){l->error=E_OUTOFMEMORY;return;}
        TypedDispatch *typed=NULL;HRESULT hr=capture_typed_dispatch(l,x,y,z,&typed);
        if(FAILED(hr)){l->error=hr;return;}
        l->ordered[l->ordered_count++]=(uint8_t)(64+l->dispatch_count);
        addref(&l->pipeline->obj);
        l->dispatches[l->dispatch_count++]=(ComputeDispatch){.pipeline=l->pipeline,.typed=typed};
        fprintf(stderr,"V07 RETAIL_TYPED_DISPATCH_RECORDED groups=%u,%u,%u\n",x,y,z);return;
    }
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
/* Reviewed Xbox list slot 61: single-action DISPATCH signatures only.
 * Retain live buffers, not their contents, until actual queue execution. */
static int indirect_operand(Device *d,Resource *r,uint64_t at,uint64_t bytes){
    return child(r?&r->obj:NULL,d,RES)&&r->id&&r->desc.Dimension==D3D12_RESOURCE_DIMENSION_BUFFER&&
        !r->mapped&&!r->reserved&&!r->backing&&!r->retail_addressed&&!r->xg_addressed&&!r->attachment_addressed&&
        resource_resident(r)&&!(at&3)&&range(r,at,bytes);
}
static void WINAPI execute_indirect_compute(List *l,NativeCommandSignature *sig,UINT max_count,
    Resource *arguments,uint64_t argument_offset,Resource *count_buffer,uint64_t count_offset){
    if(!state_recording(l,1))return;
    Device *d=l->obj.parent;
    if(!child(sig?&sig->obj:NULL,d,COMMANDSIGNATURE)||!child(arguments?&arguments->obj:NULL,d,RES)||
       (count_buffer&&!child(&count_buffer->obj,d,RES))||(argument_offset|count_offset)&3){
        l->error=E_INVALIDARG;return;
    }
    if(sig->native_kind!=2||sig->root||!l->pipeline||!l->pipeline->retail_compute){l->error=E_NOTIMPL;return;}
    if(!max_count)return;
    if(max_count>64||sig->stride<12||sig->stride>4096||(sig->stride&3)||
       !indirect_operand(d,arguments,argument_offset,(uint64_t)(max_count-1)*sig->stride+12)||
       (count_buffer?!indirect_operand(d,count_buffer,count_offset,4):count_offset!=0)||
       l->dispatch_count>=64||l->ordered_count>=sizeof(l->ordered)){l->error=E_INVALIDARG;return;}
    if(!reserve_dispatch(l)){l->error=E_OUTOFMEMORY;return;}
    TypedDispatch *t=NULL;HRESULT hr=capture_typed_dispatch(l,1,1,1,&t);
    if(FAILED(hr)){l->error=hr;return;}
    t->indirect_args=arguments;addref(&arguments->obj);
    t->indirect_count=count_buffer;if(count_buffer)addref(&count_buffer->obj);
    t->argument_offset=argument_offset;t->count_offset=count_offset;t->max_count=max_count;t->stride=sig->stride;
    l->ordered[l->ordered_count++]=(uint8_t)(64+l->dispatch_count);
    addref(&l->pipeline->obj);
    l->dispatches[l->dispatch_count++]=(ComputeDispatch){.pipeline=l->pipeline,.typed=t};
}
static void WINAPI constants(List *l,UINT index,UINT count,const void *data,UINT offset){
    if(!graphics_recording(l))return;
    if(l->root&&(l->root->metadata_only||l->root->compute)){
        unsigned kinds[32],extents[32];
        int params=wh_raster_root_recording_profile(l->root,kinds,NULL,extents,NULL,0);
        if(params<0)params=wh_raster_root_recording_profile(l->root,kinds,NULL,extents,NULL,1);
        if(params<0||index>=(UINT)params||kinds[index]!=1||!data||!count||
            offset>extents[index]||count>extents[index]-offset){l->error=E_INVALIDARG;return;}
        unsigned start=0;
        for(UINT i=0;i<index;i++)start+=extents[i];
        uint32_t values[64];SIZE_T got=0;
        if(!ReadProcessMemory(GetCurrentProcess(),data,values,count*4,&got)||got!=count*4){l->error=E_INVALIDARG;return;}
        memcpy(l->graphics.values+start+offset,values,count*4);
        for(UINT i=0;i<count;i++)l->graphics.initialized|=UINT64_C(1)<<(start+offset+i);
        return;
    }
    if(!l->root||wh_retail_raster_candidate(l->root)||index||!count||!data||offset>4||count>4-offset){l->error=E_INVALIDARG;return;}
    memcpy(l->constants+offset,data,count*4);l->mask|=((1u<<count)-1)<<offset;
}
static void WINAPI graphics_constant(List *l,UINT index,UINT value,UINT offset){constants(l,index,1,&value,offset);}
static void WINAPI topology(List *l,UINT type){
    if(!graphics_recording(l))return;
    if(type!=4&&(!input_enabled(l->obj.parent)||type!=5)){l->error=E_NOTIMPL;return;}l->topology=type;
}
static void WINAPI viewport(List *l,UINT n,const D3D12_VIEWPORT *v){
    if(!graphics_recording(l))return;
    if(n!=1||!v){l->error=E_NOTIMPL;return;}l->viewport=*v;l->has_viewport=1;
}
static void WINAPI scissors(List *l,UINT n,const RECT *r){
    if(!graphics_recording(l))return;
    if(n!=1||!r){l->error=E_NOTIMPL;return;}l->scissor=*r;l->has_scissor=1;
}
static int native_depth_owned(Resource *r){
    return r&&r->id&&retail_depth_desc(&r->desc)&&!r->reserved&&!r->mapped&&
        !r->backing&&!r->retail_addressed&&!r->xg_addressed&&resource_resident(r)&&addressed_attachment_execution(r);
}
static Resource *input_dsv(List *l,D3D12_CPU_DESCRIPTOR_HANDLE handle){
    Descriptor *s=descriptor_span(l->obj.parent,D3D12_DESCRIPTOR_HEAP_TYPE_DSV,handle.ptr,1);
    if(!s||s->kind!=VIEW_DSV||!native_depth_owned(s->resource)||s->data.dsv.Flags)return NULL;
    return s->resource;
}
static void WINAPI targets(List *l,UINT n,const D3D12_CPU_DESCRIPTOR_HANDLE *handles,BOOL contiguous,const D3D12_CPU_DESCRIPTOR_HANDLE *depth){
    if(!graphics_recording(l))return;
    if(!n||n>8||!handles||((n>1||depth)&&!input_enabled(l->obj.parent))){l->error=E_NOTIMPL;return;}
    Resource *z=depth?input_dsv(l,*depth):NULL,*colors[8]={0};
    if(depth&&!z){l->error=E_INVALIDARG;return;}
    for(UINT i=0;i<n;i++){
        SIZE_T handle=contiguous?handles[0].ptr:handles[i].ptr;
        if(contiguous){if(handle>SIZE_MAX-i*WH_DESCRIPTOR_STRIDE){l->error=E_INVALIDARG;return;}handle+=i*WH_DESCRIPTOR_STRIDE;}
        Resource **r=rtv_slot(l->obj.parent,handle);
        if(!r||!*r){l->error=E_INVALIDARG;return;}
        colors[i]=*r;
        if(i&&(colors[i]->desc.Width!=colors[0]->desc.Width||colors[i]->desc.Height!=colors[0]->desc.Height||colors[i]->desc.SampleDesc.Count!=colors[0]->desc.SampleDesc.Count)){l->error=E_INVALIDARG;return;}
        for(UINT j=0;j<i;j++)if(colors[i]==colors[j]){l->error=E_INVALIDARG;return;}
    }
    if(z&&(z->desc.Width!=colors[0]->desc.Width||z->desc.Height!=colors[0]->desc.Height||z->desc.SampleDesc.Count!=colors[0]->desc.SampleDesc.Count)){l->error=E_INVALIDARG;return;}
    if(z)addref(&z->obj);
    for(UINT i=0;i<n;i++)addref(&colors[i]->obj);
    if(l->depth_target)release(&l->depth_target->obj);l->depth_target=z;
    if(l->target)release(&l->target->obj);l->target=colors[0];
    for(UINT i=0;i<l->extra_count;i++){release(&l->extra_targets[i]->obj);l->extra_targets[i]=NULL;}
    l->extra_count=n-1;for(UINT i=0;i<l->extra_count;i++)l->extra_targets[i]=colors[i+1];
}
void WINAPI WhNativeStencilRef(List *l,UINT ref){
    if(!graphics_recording(l))return;
    if(!input_enabled(l->obj.parent)||ref>255){l->error=E_INVALIDARG;return;}l->stencil_ref=ref;
}
void WINAPI WhNativeClearDepth(List *l,D3D12_CPU_DESCRIPTOR_HANDLE handle,D3D12_CLEAR_FLAGS flags,FLOAT depth,UINT8 stencil,UINT rect_count,const RECT *rects){
    if(!graphics_recording(l))return;
    Resource *z=input_dsv(l,handle);
    if(!input_enabled(l->obj.parent)||!z||rect_count||rects||!isfinite(depth)||depth<0||depth>1){l->error=E_INVALIDARG;return;}
    DXGI_FORMAT fmt=retail_depth_format(z->desc.Format);
    UINT mask=(fmt==20||fmt==45)?3:1;
    if((UINT)flags!=mask||(mask==1&&stencil)){l->error=E_NOTIMPL;return;}
    uint32_t bits;memcpy(&bits,&depth,4);
    uint64_t words[6]={WH_DEPTH_CLEAR_OP,z->id,bits,stencil,0,0};
    image_record(l,z,NULL,words,D3D12_RESOURCE_STATE_DEPTH_WRITE,D3D12_RESOURCE_STATE_DEPTH_WRITE);
}
/* Normalized input entry points shared by control exports and reviewed
 * retail slots. All view ownership is captured atomically. */
static int input_buffer(const Resource *r){
    return r&&r->id&&r->desc.Dimension==D3D12_RESOURCE_DIMENSION_BUFFER&&
        !r->reserved&&!r->backing&&!r->retail_addressed&&!r->xg_addressed&&!r->attachment_addressed;
}
/* Private preparation bridge. The command execution caller must hold
 * the heap/root references and serialize native VA index mutation under
 * the provider's existing contract. This is not a draw admission API. */
typedef struct {Device *device;uint64_t table;WhGraphicsRecordRanges ranges;} WhGuestGraphicsCapture;
static void *retain_graphics_record_range(void *ctx,uint64_t address,uint64_t bytes,WhGraphicsGuestBuffer *out){
    Device *d=ctx;uint64_t offset;int ambiguous;
    Resource *r=retain_gpu_buffer(d,address,bytes,&offset,&ambiguous);
    if(!r)return NULL;
    if(!input_buffer(r)||r->mapped||!resource_resident(r)||!r->va||address-r->va!=offset||
       !range(r,offset,bytes)){
        release(&r->obj);return NULL;
    }
    *out=(WhGraphicsGuestBuffer){r->va,r->id,0,r->desc.Width};return r;
}
static void release_graphics_record_range(void *ctx,void *owner){(void)ctx;release(&((Resource *)owner)->obj);}
static HRESULT wh_guest_graphics_capture_impl(Device *d,Root *root,Heap *heap,uint64_t handle,
    const uint8_t *vs,size_t nv,const uint8_t *ps,size_t np,WhGuestGraphicsCapture *out,
    const uint64_t *bound_tables,int raw){
    const char *observe=getenv("WORMHOLE_NATIVE_GRAPHICS_RAW_OBSERVE");
    if(raw&&(!observe||strcmp(observe,"1")||!bound_tables))return E_NOTIMPL;
    const char *enabled=getenv("WORMHOLE_NATIVE_GRAPHICS_BINDLESS_RECORDING");
    if(!enabled||strcmp(enabled,"1")||!d||!d->input_assembly||!out||out->table||out->device||out->ranges.count)return E_NOTIMPL;
    if(!child(root?&root->obj:NULL,d,ROOT)||!child(heap?&heap->obj:NULL,d,HEAP)||
       !heap->free_arena||heap->desc.Type!=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV||
       heap->desc.Flags!=D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE||handle<heap->base||
       (handle-heap->base)%WH_DESCRIPTOR_STRIDE||!vs||!ps||!nv||!np||
       root->len>1048576||nv>1048576||np>1048576)return E_INVALIDARG;
    size_t pair_bytes=12+root->len+nv+np;
    uint8_t *pair=malloc(pair_bytes);if(!pair)return E_OUTOFMEMORY;
    uint8_t reply[WH_GRAPHICS_RECORD_PLAN_BYTES];WhGraphicsRecordPlan plan;
    if(!wh_graphics_record_plan_request(root->bytes,root->len,vs,nv,ps,np,pair,pair_bytes)){free(pair);return E_INVALIDARG;}
    HRESULT hr=status(wh_rpc_call(&d->rpc,raw?WH_GRAPHICS_RAW_PLAN_RPC:WH_GRAPHICS_RECORD_PLAN_RPC,pair,pair_bytes,reply,sizeof(reply)));free(pair);
    if(FAILED(hr))return hr;
    if(!wh_graphics_record_plan_decode(reply,sizeof(reply),&plan))return E_FAIL;
    unsigned kinds[32],types[32];
    int params=wh_raster_root_recording_profile(root,kinds,NULL,NULL,types,1);
    if(params<0||plan.parameter>=(unsigned)params||kinds[plan.parameter]!=0||
       types[plan.parameter]!=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV||
       (bound_tables&&bound_tables[plan.parameter]!=handle))return E_INVALIDARG;
    WhGraphicsRecord records[32];
    uint64_t first=(handle-heap->base)/WH_DESCRIPTOR_STRIDE;
    if(first>=heap->desc.NumDescriptors)return E_INVALIDARG;
    AcquireSRWLockShared(&d->heap_lock);
    size_t count=wh_graphics_record_collect(&plan,(const uint8_t *)(uintptr_t)heap->base,
        (size_t)heap->desc.NumDescriptors*WH_DESCRIPTOR_STRIDE,(size_t)first,records,32);
    ReleaseSRWLockShared(&d->heap_lock);
    if(!count)return E_INVALIDARG;
    WhGuestGraphicsCapture pending={0};
    if(!wh_graphics_record_ranges(&plan,records,d,retain_graphics_record_range,release_graphics_record_range,&pending.ranges))return E_INVALIDARG;
    size_t capacity=32+pair_bytes+40*count+32*pending.ranges.count;
    uint8_t *wire=malloc(capacity);
    if(!wire)hr=E_OUTOFMEMORY;
    else{
        size_t n=wh_graphics_record_wire(plan.parameter,root->bytes,root->len,vs,nv,ps,np,records,count,
            pending.ranges.ranges,pending.ranges.count,wire,capacity);
        uint8_t id[8]={0};hr=n?status(wh_rpc_call(&d->rpc,raw?WH_GRAPHICS_RAW_CAPTURE_RPC:WH_GRAPHICS_RECORD_CAPTURE_RPC,wire,n,id,sizeof(id))):E_INVALIDARG;
        free(wire);
        if(SUCCEEDED(hr)){pending.table=wh_get64(id);if(!pending.table)hr=E_FAIL;}
    }
    if(FAILED(hr)){wh_graphics_record_ranges_release(&pending.ranges,d,release_graphics_record_range);return hr;}
    addref(&d->obj);pending.device=d;*out=pending;return S_OK;
}
HRESULT wh_guest_graphics_capture(Device *d,Root *root,Heap *heap,uint64_t handle,
    const uint8_t *vs,size_t nv,const uint8_t *ps,size_t np,WhGuestGraphicsCapture *out){
    return wh_guest_graphics_capture_impl(d,root,heap,handle,vs,nv,ps,np,out,NULL,0);
}
/* Raw observation uses the recorded table binding, not a caller-provided
 * address. Must be called under the list's execution synchronization
 * contract; never issue a draw with the returned observation table. */
HRESULT wh_guest_graphics_raw_observe(List *l,const uint8_t *vs,size_t nv,
    const uint8_t *ps,size_t np,WhGuestGraphicsCapture *out){
    if(!l||!l->root||!l->bound_heaps[0]||!l->graphics_tables[0])return E_INVALIDARG;
    return wh_guest_graphics_capture_impl(l->obj.parent,l->root,l->bound_heaps[0],
        l->graphics_tables[0],vs,nv,ps,np,out,l->graphics_tables,1);
}
/* Whole directly indexed sampler heap snapshot. The caller must retain
 * root/heap identity and independently qualify all shader indices before
 * binding this table. It shares the resource snapshot retirement path. */
HRESULT wh_guest_graphics_sampler_capture(Device *d,Heap *heap,WhGuestGraphicsCapture *out){
    const char *enabled=getenv("WORMHOLE_NATIVE_GRAPHICS_BINDLESS_RECORDING");
    if(!enabled||strcmp(enabled,"1")||!d||!d->input_assembly||!out||
       out->table||out->device||out->ranges.count)return E_NOTIMPL;
    if(!child(heap?&heap->obj:NULL,d,HEAP)||!heap->free_arena||
       heap->desc.Type!=D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER||
       heap->desc.Flags!=D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE||
       !heap->desc.NumDescriptors||heap->desc.NumDescriptors>2048)return E_INVALIDARG;
    size_t cap=16+16*(size_t)heap->desc.NumDescriptors;uint8_t *wire=malloc(cap);
    if(!wire)return E_OUTOFMEMORY;
    AcquireSRWLockShared(&d->heap_lock);
    size_t n=wh_graphics_sampler_wire((const uint8_t *)(uintptr_t)heap->base,
        (size_t)heap->desc.NumDescriptors*WH_DESCRIPTOR_STRIDE,wire,cap);
    ReleaseSRWLockShared(&d->heap_lock);
    uint8_t id[8]={0};HRESULT hr=n?status(wh_rpc_call(&d->rpc,WH_GRAPHICS_SAMPLER_CAPTURE_RPC,wire,n,id,sizeof(id))):E_INVALIDARG;
    free(wire);if(FAILED(hr))return hr;
    uint64_t table=wh_get64(id);if(!table)return E_FAIL;
    addref(&d->obj);*out=(WhGuestGraphicsCapture){.device=d,.table=table};return S_OK;
}
HRESULT wh_guest_graphics_retire(WhGuestGraphicsCapture *capture){
    if(!capture||!capture->device||!capture->table)return E_INVALIDARG;
    Device *d=capture->device;uint8_t wire[8];wh_put64(wire,capture->table);
    HRESULT hr=status(wh_rpc_call(&d->rpc,WH_GRAPHICS_RECORD_RELEASE_RPC,wire,sizeof(wire),NULL,0));
    if(FAILED(hr))return hr; /* Preserve ownership on failed retirement. */
    wh_graphics_record_ranges_release(&capture->ranges,d,release_graphics_record_range);
    memset(capture,0,sizeof(*capture));release(&d->obj);return S_OK;
}
static int input_resolve(List *l,uint64_t address,UINT bytes,UINT stride,InputBinding *out){
    if(!address||!bytes)return 0;
    Resource *r=wh_va_find(&l->obj.parent->va_index,address,bytes);
    if(!input_buffer(r)||address<r->va||!range(r,address-r->va,bytes))return 0;
    addref(&r->obj);*out=(InputBinding){r,address-r->va,bytes,stride};return 1;
}
static void WINAPI input_vertices(List *l,UINT first,UINT count,const D3D12_VERTEX_BUFFER_VIEW *views){
    if(!graphics_recording(l))return;
    if(!input_enabled(l->obj.parent)||first>32||count>32-first){l->error=E_INVALIDARG;return;}
    if(!views){
        for(UINT i=0;i<count;i++)input_binding_clear(&l->input.vertices[first+i]);
        return;
    }
    InputBinding pending[32]={0};int valid=1;
    for(UINT i=0;i<count;i++){
        D3D12_VERTEX_BUFFER_VIEW v;SIZE_T got=0;
        if(!ReadProcessMemory(GetCurrentProcess(),views+i,&v,sizeof(v),&got)||got!=sizeof(v)){valid=0;break;}
        if(!v.BufferLocation&&!v.SizeInBytes&&!v.StrideInBytes)continue;
        if(v.StrideInBytes>2048||!input_resolve(l,v.BufferLocation,v.SizeInBytes,v.StrideInBytes,&pending[i])){valid=0;break;}
    }
    if(!valid){for(UINT i=0;i<count;i++)input_binding_clear(&pending[i]);l->error=E_INVALIDARG;return;}
    for(UINT i=0;i<count;i++){input_binding_clear(&l->input.vertices[first+i]);l->input.vertices[first+i]=pending[i];}
}
static void WINAPI input_index(List *l,const D3D12_INDEX_BUFFER_VIEW *view){
    if(!graphics_recording(l))return;
    if(!input_enabled(l->obj.parent)){l->error=E_NOTIMPL;return;}
    InputBinding b={0};UINT format=0;
    if(view){
        D3D12_INDEX_BUFFER_VIEW v;SIZE_T got=0;
        if(!ReadProcessMemory(GetCurrentProcess(),view,&v,sizeof(v),&got)||got!=sizeof(v)){l->error=E_INVALIDARG;return;}
        UINT width=v.Format==DXGI_FORMAT_R16_UINT?2:v.Format==DXGI_FORMAT_R32_UINT?4:0;
        if(!width||v.BufferLocation%width||v.SizeInBytes%width||!input_resolve(l,v.BufferLocation,v.SizeInBytes,0,&b)){
            l->error=E_INVALIDARG;return;
        }
        format=v.Format;
    }
    input_binding_clear(&l->input.index);l->input.index=b;l->input.index_format=format;
}
/* RPC 111 keeps its four-word row. The high bit of kind denotes
   DESCRIPTORS_VOLATILE; older providers reject it rather than recording
   a stale descriptor. The low bits retain the original kind values. */
#define WH_GRAPHICS_TABLE_VOLATILE UINT32_C(0x80000000)
static HRESULT capture_graphics_table_rows(Pipeline *p,InputSnapshot *s,int execution,const GraphicsArgs *args){
    unsigned kinds[32],extents[32];
    int params=wh_raster_root_recording_profile(p->root,kinds,NULL,extents,NULL,0);
    if(params<0)return E_INVALIDARG;
    if(p->table_count>128||s->table_count>p->table_count)return E_INVALIDARG;
    for(UINT i=0;i<p->table_count;i++){
        const uint32_t *plan=p->table_plan[i];UINT param=plan[0],slot=plan[1],kind=plan[2]&~WH_GRAPHICS_TABLE_VOLATILE,stages=plan[3];
        int is_volatile=(plan[2]&WH_GRAPHICS_TABLE_VOLATILE)!=0;
        if(param>=(UINT)params||!stages||(stages&~34u)||kind>6)return E_INVALIDARG;
        if(kind==6){
            if(is_volatile||kinds[param]!=1||slot>=extents[param])return E_INVALIDARG;
            if(execution)continue;
            unsigned word=slot;for(UINT j=0;j<param;j++)word+=extents[j];
            if(word>=64||!args||!(args->initialized&(UINT64_C(1)<<word))||s->table_count>=p->table_count)return E_INVALIDARG;
            s->table[s->table_count++]=(GraphicsTableRow){NULL,0,0,param,slot,kind,stages,args->values[word]};
            continue;
        }
        if(kinds[param]!=0)return E_INVALIDARG;
        Heap *h=s->table_heaps[kind==3?1:0];uint64_t base=h?gpu_handle(h):0;
        if(!base||h->free_arena)return E_NOTIMPL;
        uint64_t handle=s->table_handles[param];
        if(handle<base||(handle-base)%WH_DESCRIPTOR_STRIDE)return E_INVALIDARG;
        uint64_t first=(handle-base)/WH_DESCRIPTOR_STRIDE;
        if(first>=h->desc.NumDescriptors||slot>=h->desc.NumDescriptors-first)return E_INVALIDARG;
        if(is_volatile!=execution)continue;
        if(s->table_count>=p->table_count)return E_INVALIDARG;
        Descriptor *v=&h->slots[first+slot];Resource *r=v->resource;uint64_t offset=0,bytes=0;
        if(kind==3){
            if(v->kind!=VIEW_SAMPLER||r)return E_INVALIDARG;
            const D3D12_SAMPLER_DESC *d=&v->data.sampler;
            UINT mode=(UINT)d->Filter|((UINT)d->AddressU<<8)|((UINT)d->AddressV<<16)|((UINT)d->AddressW<<24);
            uint32_t bias,lo,hi;memcpy(&bias,&d->MipLODBias,4);memcpy(&lo,&d->MinLOD,4);memcpy(&hi,&d->MaxLOD,4);
            s->table[s->table_count++]=(GraphicsTableRow){NULL,(uint64_t)lo|((uint64_t)hi<<32),0,param,slot,kind,stages,(uint64_t)mode|((uint64_t)bias<<32)};
            continue;
        }
        if(kind==0){
            if(v->kind!=VIEW_CBV||!input_buffer(r)||v->data.cbv.BufferLocation<r->va)return E_INVALIDARG;
            offset=v->data.cbv.BufferLocation-r->va;bytes=v->data.cbv.SizeInBytes;
            if(!range(r,offset,bytes))return E_INVALIDARG;
        }else if(kind==1){
            if(v->kind!=VIEW_SRV||!input_buffer(r)||v->data.srv.ViewDimension!=D3D12_SRV_DIMENSION_BUFFER)return E_INVALIDARG;
            const D3D12_BUFFER_SRV *b=&v->data.srv.Buffer;
            if(!buffer_view_range(r,b->FirstElement,b->NumElements,b->StructureByteStride,b->Flags==D3D12_BUFFER_SRV_FLAG_RAW,v->data.srv.Format))return E_INVALIDARG;
            UINT stride=b->Flags==D3D12_BUFFER_SRV_FLAG_RAW?4:b->StructureByteStride;
            offset=b->FirstElement*stride;bytes=(uint64_t)b->NumElements*stride;
        }else if(kind==4){
            if(v->kind!=VIEW_UAV||!input_buffer(r)||!(r->desc.Flags&D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)||v->data.uav.ViewDimension!=D3D12_UAV_DIMENSION_BUFFER)return E_INVALIDARG;
            const D3D12_BUFFER_UAV *b=&v->data.uav.Buffer;
            if(b->CounterOffsetInBytes||!buffer_view_range(r,b->FirstElement,b->NumElements,b->StructureByteStride,b->Flags==D3D12_BUFFER_UAV_FLAG_RAW,v->data.uav.Format))return E_INVALIDARG;
            UINT stride=b->Flags==D3D12_BUFFER_UAV_FLAG_RAW?4:b->StructureByteStride;
            offset=b->FirstElement*stride;bytes=(uint64_t)b->NumElements*stride;
        }else if(kind==5){
            if(!barrier_image_owned(r)||r->desc.SampleDesc.Count!=1||
                !(r->desc.Flags&D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)||r->desc.Layout!=D3D12_TEXTURE_LAYOUT_UNKNOWN)return E_INVALIDARG;
            if(v->kind==VIEW_NATIVE_UAV){
                if(!texture_float_plane(&r->desc))return E_INVALIDARG;
            }else if(v->kind!=VIEW_UAV||v->data.uav.ViewDimension!=D3D12_UAV_DIMENSION_TEXTURE2D||
                v->data.uav.Format!=r->desc.Format||v->data.uav.Texture2D.MipSlice||v->data.uav.Texture2D.PlaneSlice)return E_INVALIDARG;
        }else{
            if(r&&r->sparse_texture){
                if(v->kind!=VIEW_NATIVE_SRV||r->desc.DepthOrArraySize!=1||
                   (v->data.native_key[3]>>28)!=9||v->data.native_key[0]!=r->id)return E_INVALIDARG;
                offset=v->data.native_key[6]&65535u;bytes=(v->data.native_key[6]>>16)+1u;
                if(offset>=r->desc.MipLevels||bytes>r->desc.MipLevels-offset)return E_INVALIDARG;
            }else{
                if(!barrier_image_owned(r)||r->desc.SampleDesc.Count!=1||(r->desc.Flags&D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE)||
                    r->desc.Layout!=D3D12_TEXTURE_LAYOUT_UNKNOWN)return E_INVALIDARG;
                if(v->kind==VIEW_NATIVE_SRV){
                    if(!texture_float_plane(&r->desc))return E_INVALIDARG;
                }else if(v->kind!=VIEW_SRV||v->data.srv.ViewDimension!=D3D12_SRV_DIMENSION_TEXTURE2D||
                    v->data.srv.Format!=r->desc.Format)return E_INVALIDARG;
            }
        }
        addref(&r->obj);s->table[s->table_count++]=(GraphicsTableRow){r,offset,bytes,param,slot,kind,stages,0};
    }
    return S_OK;
}
static HRESULT capture_graphics_tables(List *l,Pipeline *p,InputSnapshot *s){
    if(p->raw_pair){
        Heap *h=l->bound_heaps[0];
        if(!h||!h->free_arena||!l->graphics_tables[0]||
            h->desc.Type!=D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)return E_INVALIDARG;
        memcpy(s->table_handles,l->graphics_tables,sizeof(s->table_handles));
        for(UINT i=0;i<2;i++)if(l->bound_heaps[i]){
            s->table_heaps[i]=l->bound_heaps[i];addref(&s->table_heaps[i]->obj);
        }
        return S_OK;
    }
    if(!p->table_count)return S_OK;
    if(p->table_count>128)return E_NOTIMPL;
    s->table=calloc(p->table_count,sizeof(*s->table));if(!s->table)return E_OUTOFMEMORY;
    memcpy(s->table_handles,l->graphics_tables,sizeof(s->table_handles));
    for(UINT i=0;i<2;i++)if(l->bound_heaps[i]){
        s->table_heaps[i]=l->bound_heaps[i];addref(&s->table_heaps[i]->obj);
    }
    HRESULT hr=capture_graphics_table_rows(p,s,0,&l->graphics);
    if(SUCCEEDED(hr))s->static_table_count=s->table_count;
    return hr;
}
/* execute_ordered is serialized by scheduler_lock and the input draw RPC
   is synchronous. Shared deferred snapshots are populated once per batch,
   then returned to their immutable recording state after retirement.
   Descriptor writes to the same slots must obey the application's D3D12
   CPU/GPU synchronization contract; this does not authorize racing writes. */
static void prepare_graphics_tables(UINT count,List *const *lists){
    for(UINT i=0;i<count;i++)for(UINT j=0;j<lists[i]->image_count;j++){
        ImageOp *op=&lists[i]->images[j];InputSnapshot *s=op->input;
        if(!s)continue;
        Pipeline *p=op->pipeline;
        if(!p||s->static_table_count>s->table_count||s->table_count>p->table_count)fatal("invalid graphics table execution snapshot");
        if(s->table_count==p->table_count)continue;
        if(s->table_count!=s->static_table_count||
            FAILED(capture_graphics_table_rows(p,s,1,NULL))||s->table_count!=p->table_count)
            fatal("volatile graphics table resolution failed");
    }
}
static void retire_graphics_tables(UINT count,List *const *lists){
    for(UINT i=0;i<count;i++)for(UINT j=0;j<lists[i]->image_count;j++){
        InputSnapshot *s=lists[i]->images[j].input;
        if(!s)continue;
        while(s->table_count>s->static_table_count){
            GraphicsTableRow *row=&s->table[--s->table_count];
            if(row->resource)release(&row->resource->obj);
            memset(row,0,sizeof(*row));
        }
    }
}
static void record_input_draw(List *l,UINT count,UINT instances,UINT first,INT base,UINT start_instance,int indexed){
    Pipeline *p=l->pipeline;Resource *target=l->target;
    D3D12_VIEWPORT v=l->viewport;RECT r=l->scissor;
    if(!input_enabled(l->obj.parent)||!p||!p->retail_raster||!target||!root_equal(p->root,l->root)||
       (p->raw_pair?wh_raster_root_recording_profile(l->root,NULL,NULL,NULL,NULL,1)<0:!wh_retail_raster_candidate(l->root))||
       !barrier_image_owned(target)||
       target->desc.SampleDesc.Count!=p->samples||p->format!=target->desc.Format||p->extra_count!=l->extra_count||
       !wh_graphics_depth_binding(p->depth_active,p->normalized_profile,p->depth_format,l->depth_target!=NULL,
           l->depth_target?retail_depth_format(l->depth_target->desc.Format):0,
           l->depth_target&&retail_depth_desc(&l->depth_target->desc)&&l->depth_target->desc.SampleDesc.Count==p->samples&&
           (!p->depth_active||native_depth_owned(l->depth_target)))||
       (l->topology!=4&&(l->topology!=5||!p->input))||
       !l->has_viewport||!l->has_scissor||(!indexed&&base)||
       !isfinite(v.TopLeftX)||!isfinite(v.TopLeftY)||!isfinite(v.Width)||!isfinite(v.Height)||v.Width<=0||v.Height<=0||
       !isfinite(v.MinDepth)||!isfinite(v.MaxDepth)||v.MinDepth<0||v.MaxDepth>1||v.MinDepth>v.MaxDepth||r.left>r.right||r.top>r.bottom||
       l->image_count>=64||l->ordered_count>=192){l->error=E_NOTIMPL;return;}
    for(UINT i=0;i<l->extra_count;i++){
        Resource *t=l->extra_targets[i];
        if(!barrier_image_owned(t)||t->desc.Format!=p->extra_formats[i]){l->error=E_INVALIDARG;return;}
    }
    InputSnapshot *s=calloc(1,sizeof(*s));if(!s){l->error=E_OUTOFMEMORY;return;}
    s->refs=1;s->device=l->obj.parent;s->viewport=v;s->scissor=r;s->topology=l->topology;
    s->extra_count=l->extra_count;for(UINT i=0;i<s->extra_count;i++){s->extra[i]=l->extra_targets[i];addref(&s->extra[i]->obj);}
    s->depth=p->depth_active?l->depth_target:NULL;s->stencil_ref=l->stencil_ref;if(s->depth)addref(&s->depth->obj);
    WhInputDraw *d=&s->draw;d->image=target->id;d->pipeline=p->id;d->count=count;d->instances=instances;d->first=first;d->base_vertex=base;d->first_instance=start_instance;
    uint32_t used=0;uint8_t specialization[272]={0},reply[8];
    wh_put64(specialization,p->id);wh_put32(specialization+8,l->topology);
    for(UINT i=0;p->input&&i<p->input->count;i++)used|=UINT32_C(1)<<p->input->elements[i].slot;
    for(UINT slot=0;slot<32;slot++)if(used&(UINT32_C(1)<<slot)){
        InputBinding b=l->input.vertices[slot];
        if(!input_buffer(b.resource)||!range(b.resource,b.offset,b.bytes))goto invalid;
        UINT i=d->view_count++;
        d->views[i]=(WhInputView){slot,b.resource->id,b.offset,b.bytes};
        s->bindings.vertices[slot]=b;addref(&b.resource->obj);
        wh_put32(specialization+16+8*i,slot);wh_put32(specialization+20+8*i,b.stride);
    }
    if(indexed){
        InputBinding b=l->input.index;
        if(!input_buffer(b.resource)||!range(b.resource,b.offset,b.bytes))goto invalid;
        d->index=(WhInputIndex){l->input.index_format,b.resource->id,b.offset,b.bytes};
        s->bindings.index=b;s->bindings.index_format=l->input.index_format;addref(&b.resource->obj);
    }
    unsigned kinds[32];UINT roots=wh_retail_raster_roots(l->root,kinds,NULL);
    for(UINT i=0;i<roots;i++)if(l->graphics.views[i]){
        Resource *b=l->graphics.views[i];uint64_t offset=l->graphics.offsets[i];
        if(!input_buffer(b)||offset>=b->desc.Width)goto invalid;
        d->roots[d->root_count++]=(WhInputRoot){i,b->id,offset};
    }
    HRESULT capture=capture_graphics_tables(l,p,s);
    if(FAILED(capture)){input_snapshot_release(s);l->error=capture;return;}
    uint8_t wire[WH_INPUT_DRAW_MAX];
    if(p->raw_pair){
        if(p->id||d->root_count||!wh_ia_draw_valid(d,1,0))goto invalid;
    }else if(!wh_ia_draw_profile(d,wire,sizeof(wire),1))goto invalid;
    if(p->input&&!p->raw_pair){
        wh_put32(specialization+12,d->view_count);
        l->error=status(wh_rpc_call(&s->device->rpc,103,specialization,16+8*d->view_count,reply,8));
        if(FAILED(l->error)){input_snapshot_release(s);return;}
        s->variant=wh_get64(reply);d->pipeline=s->variant;
        if(!s->variant)goto invalid;
    }
    uint64_t words[6]={WH_INPUT_IMAGE_OP,target->id,0,0,0,0};
    if(!image_record(l,target,NULL,words,D3D12_RESOURCE_STATE_RENDER_TARGET,D3D12_RESOURCE_STATE_RENDER_TARGET)){
        input_snapshot_release(s);return;
    }
    ImageOp *op=&l->images[l->image_count-1];op->input=s;op->pipeline=p;addref(&p->obj);
    op->graphics=l->graphics;retain_graphics_args(&op->graphics);
    return;
invalid:
    input_snapshot_release(s);l->error=E_INVALIDARG;
}
/* Slot 61 supports single-action draw, indexed draw and dispatch.
 * Capture bindings now, but read argument bytes at actual execution. */
static void WINAPI execute_indirect(List *l,NativeCommandSignature *sig,UINT max_count,
    Resource *arguments,uint64_t argument_offset,Resource *count_buffer,uint64_t count_offset){
    Device *d=l->obj.parent;
    if(!child(sig?&sig->obj:NULL,d,COMMANDSIGNATURE)){
        l->error=E_INVALIDARG;return;
    }
    if(sig->native_kind==2){
        execute_indirect_compute(l,sig,max_count,arguments,argument_offset,count_buffer,count_offset);
        return;
    }
    if(!graphics_recording(l))return;
    if(sig->native_kind>1||sig->root||!l->pipeline||!l->pipeline->retail_raster||
       l->pipeline->raw_pair){l->error=E_NOTIMPL;return;}
    if(!child(arguments?&arguments->obj:NULL,d,RES)||
       (count_buffer&&!child(&count_buffer->obj,d,RES))||
       ((argument_offset|count_offset)&3)||(!count_buffer&&count_offset)){
        l->error=E_INVALIDARG;return;
    }
    if(!max_count)return;
    const UINT record=sig->native_kind==1?20:16;
    if(max_count>64||sig->stride<record||sig->stride>4096||(sig->stride&3)||
       !indirect_operand(d,arguments,argument_offset,(uint64_t)(max_count-1)*sig->stride+record)||
       (count_buffer&&!indirect_operand(d,count_buffer,count_offset,4))){
        l->error=E_INVALIDARG;return;
    }
    const UINT before=l->image_count;
    /* Placeholder fields encode the snapshot only. Never submitted as a
     * direct draw; the host replaces them with the real live arguments. */
    record_input_draw(l,1,1,0,0,0,sig->native_kind==1);
    if(FAILED(l->error))return;
    if(l->image_count!=before+1||!l->images[before].input){l->error=E_FAIL;return;}
    InputSnapshot *s=l->images[before].input;
    s->indirect_args=arguments;addref(&arguments->obj);
    s->indirect_count=count_buffer;if(count_buffer)addref(&count_buffer->obj);
    s->argument_offset=argument_offset;s->count_offset=count_offset;
    s->max_count=max_count;s->stride=sig->stride;
}
void WINAPI WhNativeInputVertices(List *l,UINT first,UINT count,const D3D12_VERTEX_BUFFER_VIEW *views){input_vertices(l,first,count,views);}
void WINAPI WhNativeInputIndex(List *l,const D3D12_INDEX_BUFFER_VIEW *view){input_index(l,view);}
void WINAPI WhNativeInputDrawIndexed(List *l,UINT count,UINT instances,UINT first,INT base,UINT start_instance){
    if(graphics_recording(l)&&count&&instances)record_input_draw(l,count,instances,first,base,start_instance,1);
}
static void WINAPI draw(List *l,UINT vertices,UINT instances,UINT first,UINT instance){
    if(!graphics_recording(l))return;
    if(l->target&&l->target->desc.SampleDesc.Count!=1&&!input_enabled(l->obj.parent)){l->error=E_NOTIMPL;return;}
    if(l->pipeline&&l->pipeline->retail_raster&&input_enabled(l->obj.parent)&&(l->pipeline->normalized_profile||l->pipeline->depth_format==DXGI_FORMAT_UNKNOWN||l->pipeline->depth_active)){record_input_draw(l,vertices,instances,first,0,instance,0);return;}
    if(l->pipeline&&l->pipeline->retail_raster){
        D3D12_VIEWPORT v=l->viewport;RECT r=l->scissor;
        // Narrow first draw profile: one full-target viewport/scissor, no
        // DSV, non-indexed triangles, zero base instance. Reject rather than substitute.
        unsigned kinds[32];unsigned root_count=wh_retail_raster_roots(l->root,kinds,NULL),bound=0;
        for(unsigned i=0;i<root_count;i++)if(l->graphics.views[i])bound++;
        if(!root_equal(l->pipeline->root,l->root)||!wh_retail_raster_candidate(l->root)||!l->target||
           (root_count&&!bound)||l->depth_target||l->extra_count||l->pipeline->depth_format!=DXGI_FORMAT_UNKNOWN||
           l->pipeline->format!=l->target->desc.Format||l->topology!=4||!l->has_viewport||!l->has_scissor||
           !vertices||!instances||(uint64_t)vertices*instances>1048576||first>UINT32_MAX-vertices||instance||
           v.TopLeftX!=0||v.TopLeftY!=0||v.Width!=(float)l->target->desc.Width||v.Height!=(float)l->target->desc.Height||v.MinDepth!=0||v.MaxDepth!=1||
           r.left!=0||r.top!=0||r.right!=(LONG)l->target->desc.Width||r.bottom!=(LONG)l->target->desc.Height){
            fprintf(stderr,"V07 RETAIL_DRAW_REJECT vertices=%u instances=%u first=%u instance=%u root=%d target=%d srv=%d dsv=%u topo=%u\n",vertices,instances,first,instance,l->root!=NULL,l->target!=NULL,bound!=0,(UINT)l->pipeline->depth_format,l->topology);
            l->error=E_NOTIMPL;return;
        }
        if(root_count==1&&kinds[0]==3&&instances==1){
            Resource *srv=l->graphics.views[0];
            uint64_t words[6]={6,l->target->id,l->pipeline->id,srv->id,l->graphics.offsets[0],(uint64_t)vertices|((uint64_t)first<<32)};
            if(image_record(l,l->target,srv,words,D3D12_RESOURCE_STATE_RENDER_TARGET,D3D12_RESOURCE_STATE_RENDER_TARGET)){
                addref(&l->pipeline->obj);l->images[l->image_count-1].pipeline=l->pipeline;
                fprintf(stderr,"V07 RETAIL_DRAW_RECORDED vertices=%u first=%u\n",vertices,first);
            }
        }else{
            uint64_t words[6]={12,l->target->id,l->pipeline->id,(uint64_t)vertices|(instances==1?0:((uint64_t)instances<<32)),first,bound};
            if(image_record(l,l->target,NULL,words,D3D12_RESOURCE_STATE_RENDER_TARGET,D3D12_RESOURCE_STATE_RENDER_TARGET)){
                ImageOp *op=&l->images[l->image_count-1];
                addref(&l->pipeline->obj);op->pipeline=l->pipeline;
                if(root_count){op->graphics=l->graphics;retain_graphics_args(&op->graphics);}
                fprintf(stderr,"V07 MULTI_ROOT_DRAW_RECORDED vertices=%u first=%u bindings=%u instances=%u\n",vertices,first,bound,instances);
            }
        }return;
    }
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
    for(unsigned i=0;i<4;i++){uint32_t bits;memcpy(&bits,&color[i],4);if(!texture_integer_clear((*slot)->desc.Format,color[i])){l->error=E_INVALIDARG;return;}words[i+2]=bits;}
    image_record(l,*slot,NULL,words,D3D12_RESOURCE_STATE_RENDER_TARGET,D3D12_RESOURCE_STATE_RENDER_TARGET);
}
/* Slot 146 measured enhanced-barrier ABI, independent of MinGW headers.
 * Project compatible enhanced layouts into the current guest state model.
 * Split/discard barriers, explicit tiled ownership and multi-subresource
 * state tracking are separate contracts and remain fail-closed. */
typedef struct { uint32_t type,count; const void *records; } WhBarrierGroup146;
typedef struct {
    uint32_t sync_before,sync_after,access_before,access_after,layout_before,layout_after;
    Resource *resource; uint32_t subresources[6],flags;
} WhTextureBarrier146;
_Static_assert(sizeof(WhBarrierGroup146)==16&&offsetof(WhBarrierGroup146,records)==8,"slot 146 group ABI");
_Static_assert(sizeof(WhTextureBarrier146)==64&&offsetof(WhTextureBarrier146,resource)==24&&
    offsetof(WhTextureBarrier146,subresources)==32&&offsetof(WhTextureBarrier146,flags)==56,"slot 146 texture ABI");
static int read_barrier146(const void *p,void *out,SIZE_T n){
    SIZE_T got=0;
    return p&&ReadProcessMemory(GetCurrentProcess(),p,out,n,&got)&&got==n;
}
/* D3D12 access and sync constants follow the documented enhanced-barrier
 * ABI, also confirmed for the measured UAV->RT title record.
 * Use a conservative full Vulkan memory dependency after validating that
 * the layout/access pair and at least one matching sync scope are present. */
static int barrier146_state(UINT layout,UINT access,UINT sync,D3D12_RESOURCE_STATES *state){
    const UINT shader_sync=0x2u|0x8u|0x10u|0x80u|0x100u|0x1000u|0x2000u;
    const UINT known_sync=0x3fffu|0x8000u;
    if(!sync||(sync&~known_sync))return 0;
    UINT required_access,allowed_sync;
    switch(layout){
    case WH_BARRIER_LAYOUT_COMMON:*state=D3D12_RESOURCE_STATE_COMMON;required_access=0;allowed_sync=known_sync;break;
    case WH_BARRIER_LAYOUT_RENDER_TARGET:*state=D3D12_RESOURCE_STATE_RENDER_TARGET;required_access=0x8;allowed_sync=0x2|0x40;break;
    case WH_BARRIER_LAYOUT_UNORDERED_ACCESS:*state=D3D12_RESOURCE_STATE_UNORDERED_ACCESS;required_access=0x10;allowed_sync=shader_sync|0x8000;break;
    case WH_BARRIER_LAYOUT_SHADER_RESOURCE:*state=D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE|D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;required_access=0x80;allowed_sync=shader_sync;break;
    case WH_BARRIER_LAYOUT_COPY_SOURCE:*state=D3D12_RESOURCE_STATE_COPY_SOURCE;required_access=0x800;allowed_sync=0x200;break;
    case WH_BARRIER_LAYOUT_COPY_DEST:*state=D3D12_RESOURCE_STATE_COPY_DEST;required_access=0x400;allowed_sync=0x200;break;
    default:return 0;
    }
    return access==required_access&&(sync&(allowed_sync|1u));
}
static int barrier146_single_range(const UINT range[6]){
    /* When NumMipLevels is zero the other range members are ignored by
     * D3D12. Both ALL_SUBRESOURCES and index zero identify this image. */
    if(!range[1])return range[0]==UINT32_MAX||range[0]==0;
    return range[0]==0&&range[1]==1&&range[2]==0&&range[3]==1&&range[4]==0&&range[5]==1;
}
static void WINAPI barrier146(List *l,UINT count,const WhBarrierGroup146 *groups){
    if(!count)return;
    if(!state_recording(l,0))return;
    if(!groups||count>64){l->error=E_INVALIDARG;return;}
    for(UINT i=0;i<count;i++){
        WhBarrierGroup146 g={0};
        uintptr_t gp=(uintptr_t)groups;
        if(gp>UINTPTR_MAX-i*sizeof(g)||!read_barrier146((const void *)(gp+i*sizeof(g)),&g,sizeof(g))){
            l->error=E_INVALIDARG;return;
        }
        if(g.type!=1||!g.count||g.count>64-l->image_count||!g.records){
            l->error=E_NOTIMPL;return;
        }
        for(UINT j=0;j<g.count;j++){
            WhTextureBarrier146 b={0};Obj o={0};uintptr_t bp=(uintptr_t)g.records;
            if(bp>UINTPTR_MAX-j*sizeof(b)||!read_barrier146((const void *)(bp+j*sizeof(b)),&b,sizeof(b))){
                l->error=E_INVALIDARG;return;
            }
            D3D12_RESOURCE_STATES before,after;
            if(!barrier146_state(b.layout_before,b.access_before,b.sync_before,&before)||
                !barrier146_state(b.layout_after,b.access_after,b.sync_after,&after)||
                b.flags||!barrier146_single_range(b.subresources)){
                fprintf(stderr,"V07 BARRIER146_REJECT reason=profile sync=%x,%x access=%x,%x layout=%u,%u flags=%x\n",
                    b.sync_before,b.sync_after,b.access_before,b.access_after,b.layout_before,b.layout_after,b.flags);
                l->error=E_NOTIMPL;return;
            }
            if(!read_barrier146(b.resource,&o,sizeof(o))||o.vt!=res_vt||o.refs<=0||!child(&o,l->obj.parent,RES)){
                l->error=E_INVALIDARG;return;
            }
            Resource *r=b.resource;
            if(!barrier_image_owned(r)||!enhanced_state_supported(r,before)||!enhanced_state_supported(r,after)){
                fprintf(stderr,"V07 BARRIER146_REJECT reason=resource dim=%u format=%u flags=%x samples=%u layout=%u state=%x\n",
                    (unsigned)r->desc.Dimension,(unsigned)r->desc.Format,(unsigned)r->desc.Flags,
                    r->desc.SampleDesc.Count,(unsigned)r->desc.Layout,(unsigned)r->state);
                l->error=E_NOTIMPL;return;
            }
            uint64_t words[6]={0,WIRE_GLOBAL_BARRIER};
            if(!image_record(l,r,NULL,words,before,after))return;
            static volatile LONG reports;
            if(InterlockedIncrement(&reports)<=32)
                fprintf(stderr,"V07 BARRIER146_RECORDED uav_to_rt=%u whole=1 format=%u state=%x\n",
                    (unsigned)(before==D3D12_RESOURCE_STATE_UNORDERED_ACCESS&&after==D3D12_RESOURCE_STATE_RENDER_TARGET),
                    (unsigned)r->desc.Format,(unsigned)r->state);
        }
    }
}
static void WINAPI transition(List *l,UINT count,const D3D12_RESOURCE_BARRIER *barriers){
    if(!count)return;
    if(!barriers||count>64){l->error=E_INVALIDARG;return;}
    for(UINT i=0;i<count;i++){
        const D3D12_RESOURCE_BARRIER *b=&barriers[i];
        if(b->Type!=D3D12_RESOURCE_BARRIER_TYPE_TRANSITION||b->Flags!=D3D12_RESOURCE_BARRIER_FLAG_NONE){l->error=E_NOTIMPL;return;}
        Resource *r=(Resource *)b->Transition.pResource;
        D3D12_RESOURCE_STATES before=b->Transition.StateBefore,after=b->Transition.StateAfter;
        if(child(r?&r->obj:NULL,l->obj.parent,RES)&&r->sparse_texture){
            if(b->Transition.Subresource!=D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES||before==after||
               !sparse_texture_state(before)||!sparse_texture_state(after)){l->error=E_NOTIMPL;return;}
            uint64_t words[6]={0};if(!image_record(l,r,NULL,words,before,after))return;continue;
        }
        if(input_enabled(l->obj.parent)&&child(r?&r->obj:NULL,l->obj.parent,RES)&&native_depth_owned(r)){
            if(l->allocator->type!=D3D12_COMMAND_LIST_TYPE_DIRECT||b->Transition.Subresource!=D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES||
               before==after||!retail_attachment_state(&r->desc,before)||!retail_attachment_state(&r->desc,after)){l->error=E_NOTIMPL;return;}
            uint64_t words[6]={0};if(!image_record(l,r,NULL,words,before,after))return;continue;
        }
        if(!child(r?&r->obj:NULL,l->obj.parent,RES)||!image_dimension(r->desc.Dimension)||
           (b->Transition.Subresource!=D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES&&(b->Transition.Subresource!=0||(r->desc.Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE3D&&(r->desc.DepthOrArraySize>1||r->desc.MipLevels>1))))||
           before==after||
           !texture_state_with_resolve(&r->desc,before,(r->desc.Flags&D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET)!=0)||
           !texture_state_with_resolve(&r->desc,after,(r->desc.Flags&D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET)!=0)||
           ((before==D3D12_RESOURCE_STATE_RENDER_TARGET||after==D3D12_RESOURCE_STATE_RENDER_TARGET)&&
            (l->allocator->type!=D3D12_COMMAND_LIST_TYPE_DIRECT||!(r->desc.Flags&D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET)))){l->error=E_NOTIMPL;return;}
        uint64_t words[6]={0};if(!image_record(l,r,NULL,words,before,after))return;
    }
}
static int texture_footprint(const Resource *image,const Resource *buffer,const D3D12_PLACED_SUBRESOURCE_FOOTPRINT *p){
    unsigned bytes=color_texel(image->desc.Format);
    return bytes&&image->desc.SampleDesc.Count==1&&buffer->desc.Dimension==D3D12_RESOURCE_DIMENSION_BUFFER&&!buffer->backing&&
        p->Footprint.Format==image->desc.Format&&p->Footprint.Width==image->desc.Width&&p->Footprint.Height==image->desc.Height&&
        p->Footprint.Depth==(image->desc.Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE3D?image->desc.DepthOrArraySize:1)&&p->Offset%512==0&&p->Footprint.RowPitch%256==0&&p->Footprint.RowPitch>=image->desc.Width*bytes&&
        range(buffer,p->Offset,(uint64_t)p->Footprint.RowPitch*((uint64_t)image->desc.Height*p->Footprint.Depth-1)+image->desc.Width*bytes);
}
/* A D3D12 subresource is mip + layer * mipCount for a single color plane. */
static UINT line_sub_width(const Resource *r,UINT index){
    if(r->desc.Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE1D||index>=(UINT)r->desc.MipLevels*r->desc.DepthOrArraySize)return 0;
    return (UINT)r->desc.Width>>(index%r->desc.MipLevels);
}
static void copy_line(List *l,const D3D12_TEXTURE_COPY_LOCATION *dst,UINT x,const D3D12_TEXTURE_COPY_LOCATION *src,const D3D12_BOX *region){
    Resource *from=(Resource *)src->pResource,*to=(Resource *)dst->pResource;
    if(src->Type==D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX&&dst->Type==D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX){
        UINT source_width=line_sub_width(from,src->SubresourceIndex),dest_width=line_sub_width(to,dst->SubresourceIndex);
        UINT begin=region?region->left:0,end=region?region->right:source_width;
        if(!source_width||!dest_width||from->desc.Format!=to->desc.Format||
           (region&&(region->top||region->front||region->bottom!=1||region->back!=1))||
           begin>=end||end>source_width||x>dest_width||end-begin>dest_width-x){l->error=E_INVALIDARG;return;}
        uint64_t words[]={10,to->id,from->id,((uint64_t)x<<32)|dst->SubresourceIndex,
            ((uint64_t)begin<<32)|src->SubresourceIndex,end-begin};
        image_record(l,to,from,words,D3D12_RESOURCE_STATE_COPY_DEST,D3D12_RESOURCE_STATE_COPY_DEST);return;
    }
    int upload=src->Type==D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT;
    const D3D12_TEXTURE_COPY_LOCATION *linear=upload?src:dst,*sub=upload?dst:src;
    Resource *im=(Resource *)sub->pResource,*buf=(Resource *)linear->pResource;
    if(linear->Type!=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT||sub->Type!=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX||
       buf->desc.Dimension!=D3D12_RESOURCE_DIMENSION_BUFFER||buf->backing||buf->retail_addressed||
       (!buf->placed&&buf->heap.Type!=(upload?D3D12_HEAP_TYPE_UPLOAD:D3D12_HEAP_TYPE_READBACK))){l->error=E_INVALIDARG;return;}
    UINT w=line_sub_width(im,sub->SubresourceIndex),texel=color_texel(im->desc.Format);
    const D3D12_PLACED_SUBRESOURCE_FOOTPRINT *p=&linear->PlacedFootprint;
    const D3D12_SUBRESOURCE_FOOTPRINT *f=&p->Footprint;
    UINT source_width=upload?f->Width:w,dest_width=upload?w:f->Width;
    UINT begin=region?region->left:0,end=region?region->right:source_width;
    if(!w||!texel||p->Offset%512||f->Format!=im->desc.Format||f->Height!=1||f->Depth!=1||
       f->RowPitch%256||(uint64_t)f->Width*texel>f->RowPitch||!range(buf,p->Offset,(uint64_t)f->Width*texel)||
       (region&&(region->top||region->front||region->bottom!=1||region->back!=1))||
       begin>=end||end>source_width||x>dest_width||end-begin>dest_width-x){l->error=E_INVALIDARG;return;}
    const UINT image_x=upload?x:begin;
    uint64_t words[]={upload?9:8,im->id,buf->id,p->Offset+(uint64_t)(upload?begin:x)*texel,end-begin,((uint64_t)image_x<<32)|sub->SubresourceIndex};
    D3D12_RESOURCE_STATES state=upload?D3D12_RESOURCE_STATE_COPY_DEST:D3D12_RESOURCE_STATE_COPY_SOURCE;
    image_record(l,im,buf,words,state,state);
}
static int plane_sub_extent(const Resource *r,UINT index,UINT *w,UINT *h){
    if(!subresource_plane(&r->desc)||index>=(UINT)r->desc.MipLevels*r->desc.DepthOrArraySize)return 0;
    UINT m=index%r->desc.MipLevels;
    *w=(UINT)(r->desc.Width>>m);if(!*w)*w=1;
    *h=r->desc.Height>>m;if(!*h)*h=1;
    return 1;
}
static void copy_mip_plane(List *l,const D3D12_TEXTURE_COPY_LOCATION *dst,const D3D12_TEXTURE_COPY_LOCATION *src){
    Resource *from=(Resource *)src->pResource,*to=(Resource *)dst->pResource;
    if(src->Type==D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX&&dst->Type==D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX){
        UINT sw,sh,dw,dh;
        if(!plane_sub_extent(from,src->SubresourceIndex,&sw,&sh)||!plane_sub_extent(to,dst->SubresourceIndex,&dw,&dh)||
           sw!=dw||sh!=dh||from->desc.Format!=to->desc.Format){l->error=E_INVALIDARG;return;}
        uint64_t words[]={15,to->id,from->id,dst->SubresourceIndex,src->SubresourceIndex,0};
        image_record(l,to,from,words,D3D12_RESOURCE_STATE_COPY_DEST,D3D12_RESOURCE_STATE_COPY_DEST);return;
    }
    const int upload=src->Type==D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT;
    const D3D12_TEXTURE_COPY_LOCATION *linear=upload?src:dst,*sub=upload?dst:src;
    Resource *im=(Resource *)sub->pResource,*buf=(Resource *)linear->pResource;
    UINT w,h,texel=color_texel(im->desc.Format);
    const D3D12_PLACED_SUBRESOURCE_FOOTPRINT *p=&linear->PlacedFootprint;
    if(linear->Type!=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT||sub->Type!=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX||
       !plane_sub_extent(im,sub->SubresourceIndex,&w,&h)||!texel||buf->desc.Dimension!=D3D12_RESOURCE_DIMENSION_BUFFER||
       buf->backing||buf->retail_addressed||(!buf->placed&&buf->heap.Type!=(upload?D3D12_HEAP_TYPE_UPLOAD:D3D12_HEAP_TYPE_READBACK))||
       p->Footprint.Format!=im->desc.Format||p->Footprint.Width!=w||p->Footprint.Height!=h||p->Footprint.Depth!=1||
       p->Offset%512||p->Footprint.RowPitch%256||p->Footprint.RowPitch<(uint64_t)w*texel||
       !range(buf,p->Offset,(uint64_t)p->Footprint.RowPitch*(h-1)+(uint64_t)w*texel)){l->error=E_INVALIDARG;return;}
    uint64_t words[]={upload?14:13,im->id,buf->id,p->Offset,p->Footprint.RowPitch,sub->SubresourceIndex};
    D3D12_RESOURCE_STATES state=upload?D3D12_RESOURCE_STATE_COPY_DEST:D3D12_RESOURCE_STATE_COPY_SOURCE;
    image_record(l,im,buf,words,state,state);
}
/* The rectangular wire only refers to native-owned typed 2D resources.
 * XG/addressed backing needs its own synchronization and remains on the
 * established full-transfer path. */
static int region_image(const Resource *r,UINT sub,UINT *w,UINT *h){
    if(!r||!r->id||r->reserved||r->mapped||r->backing||r->retail_addressed||r->xg_addressed||
       r->attachment_addressed||r->desc.Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE2D||
       r->desc.SampleDesc.Count!=1||(!color_texel(r->desc.Format)&&!native_bc_desc(&r->desc))||!resource_resident((Resource*)r))return 0;
    if(subresource_plane(&r->desc))return plane_sub_extent(r,sub,w,h);
    if(sub||r->desc.MipLevels!=1||r->desc.DepthOrArraySize!=1||
       !(texture_desc(&r->desc)||retail_native_color_desc(&r->desc)))return 0;
    *w=(UINT)r->desc.Width;*h=r->desc.Height;return 1;
}
static uint64_t region_words(UINT x,UINT y,UINT w,UINT h){
    return (uint64_t)x|((uint64_t)y<<16)|((uint64_t)w<<32)|((uint64_t)h<<48);
}
static int region_fits(UINT x,UINT y,UINT w,UINT h,UINT width,UINT height){
    return w&&h&&x<=width&&y<=height&&w<=width-x&&h<=height-y&&
        x<=65535&&y<=65535&&w<=65535&&h<=65535;
}
static int region_buffer(const Resource *r,const D3D12_PLACED_SUBRESOURCE_FOOTPRINT *p,UINT texel,UINT block,DXGI_FORMAT format,int upload){
    const D3D12_SUBRESOURCE_FOOTPRINT *f=&p->Footprint;
    if(!r||r->desc.Dimension!=D3D12_RESOURCE_DIMENSION_BUFFER||r->reserved||r->mapped||r->backing||r->retail_addressed||
       (!r->placed&&r->heap.Type!=(upload?D3D12_HEAP_TYPE_UPLOAD:D3D12_HEAP_TYPE_READBACK))||
       !resource_resident((Resource*)r)||!f->Width||!f->Height||f->Width>16384||f->Height>16384||
       f->Depth!=1||f->Format!=format||p->Offset%512||f->RowPitch%256||!texel||((uint64_t)f->Width+block-1)/block*texel>f->RowPitch)return 0;
    return range(r,p->Offset,(uint64_t)f->RowPitch*((f->Height+block-1)/block-1)+((uint64_t)f->Width+block-1)/block*texel);
}
static void copy_rect_2d(List *l,const D3D12_TEXTURE_COPY_LOCATION *dst,UINT x,UINT y,
    const D3D12_TEXTURE_COPY_LOCATION *src,const D3D12_BOX *box){
    Resource *a=(Resource*)src->pResource,*b=(Resource*)dst->pResource;
    UINT sw=0,sh=0,dw=0,dh=0;
    int si=src->Type==D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,di=dst->Type==D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX;
    if(!si&&!di){l->error=E_INVALIDARG;return;}
    const DXGI_FORMAT fmt=si?a->desc.Format:b->desc.Format;
    UINT element=color_texel(fmt),block=1;
    if(native_bc_format(fmt,&element))block=4;
    if(!element){l->error=E_INVALIDARG;return;}
    if(si&&!region_image(a,src->SubresourceIndex,&sw,&sh)){l->error=E_NOTIMPL;return;}
    if(di&&!region_image(b,dst->SubresourceIndex,&dw,&dh)){l->error=E_NOTIMPL;return;}
    if(si&&di){
        if(a->desc.Format!=b->desc.Format){l->error=E_INVALIDARG;return;}
    }else{
        const int upload=!si;
        Resource *im=upload?b:a,*buf=upload?a:b;
        const D3D12_TEXTURE_COPY_LOCATION *linear=upload?src:dst;
        if(linear->Type!=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT||
           !region_buffer(buf,&linear->PlacedFootprint,element,block,im->desc.Format,upload)){l->error=E_INVALIDARG;return;}
        const D3D12_SUBRESOURCE_FOOTPRINT *f=&linear->PlacedFootprint.Footprint;
        if(upload){sw=f->Width;sh=f->Height;if(block>1){if(sw==(dw+block-1)/block*block)sw=dw;if(sh==(dh+block-1)/block*block)sh=dh;}}
        else{dw=f->Width;dh=f->Height;if(block>1){if(dw==(sw+block-1)/block*block)dw=sw;if(dh==(sh+block-1)/block*block)dh=sh;}}
    }
    UINT sx=box?box->left:0,sy=box?box->top:0,right=box?box->right:sw,bottom=box?box->bottom:sh;
    if((box&&(box->front||box->back!=1))||right<=sx||bottom<=sy||
       !region_fits(sx,sy,right-sx,bottom-sy,sw,sh)||!region_fits(x,y,right-sx,bottom-sy,dw,dh)){l->error=E_INVALIDARG;return;}
    UINT width=right-sx,height=bottom-sy;
    if(sx%block||sy%block||x%block||y%block||
       (width%block&&(right!=sw||x+width!=dw))||(height%block&&(bottom!=sh||y+height!=dh))){l->error=E_INVALIDARG;return;}
    if(si&&di){
        uint64_t words[]={18,b->id,a->id,((uint64_t)src->SubresourceIndex<<32)|dst->SubresourceIndex,
            region_words(sx,sy,x,y),((uint64_t)height<<32)|width};
        image_record(l,b,a,words,D3D12_RESOURCE_STATE_COPY_DEST,D3D12_RESOURCE_STATE_COPY_DEST);return;
    }
    const int upload=!si;
    const D3D12_TEXTURE_COPY_LOCATION *linear=upload?src:dst,*sub=upload?dst:src;
    Resource *im=upload?b:a,*buf=upload?a:b;
    const D3D12_PLACED_SUBRESOURCE_FOOTPRINT *p=&linear->PlacedFootprint;
    uint64_t offset=p->Offset+(uint64_t)((upload?sy:y)/block)*p->Footprint.RowPitch+(uint64_t)((upload?sx:x)/block)*element;
    if(offset%4||offset%element){l->error=E_INVALIDARG;return;}
    uint64_t words[]={upload?17:16,im->id,buf->id,offset,((uint64_t)sub->SubresourceIndex<<32)|p->Footprint.RowPitch,
        region_words(upload?x:sx,upload?y:sy,width,height)};
    D3D12_RESOURCE_STATES state=upload?D3D12_RESOURCE_STATE_COPY_DEST:D3D12_RESOURCE_STATE_COPY_SOURCE;
    image_record(l,im,buf,words,state,state);
}
static int sparse_copy_buffer(Resource *r,int upload){
    return r&&r->id&&r->desc.Dimension==D3D12_RESOURCE_DIMENSION_BUFFER&&
        !r->mapped&&!r->reserved&&!r->placed&&!r->pageable&&!r->backing&&!r->retail_addressed&&
        !r->xg_addressed&&!r->attachment_addressed&&resource_resident(r)&&
        r->heap.Type==(upload?D3D12_HEAP_TYPE_UPLOAD:D3D12_HEAP_TYPE_READBACK);
}
static int sparse_copy_extent(Resource *r,UINT sub,UINT *w,UINT *h){
    if(!r||!r->id)return 0;
    if(!r->sparse_texture){
        if(r->desc.Layout!=D3D12_TEXTURE_LAYOUT_UNKNOWN)return 0;
        return region_image(r,sub,w,h);
    }
    if(sub>=r->sparse_texture->layers*r->sparse_texture->mips)return 0;
    UINT mip=sub%r->desc.MipLevels;
    *w=wh_st_dim((UINT)r->desc.Width,mip);*h=wh_st_dim(r->desc.Height,mip);return 1;
}
static void copy_sparse_images(List *l,const D3D12_TEXTURE_COPY_LOCATION *dst,UINT x,UINT y,
    const D3D12_TEXTURE_COPY_LOCATION *src,const D3D12_BOX *box){
    Resource *a=(Resource*)src->pResource,*b=(Resource*)dst->pResource;
    UINT sw=0,sh=0,dw=0,dh=0;
    if((!a->sparse_texture&&!b->sparse_texture)||a==b||a->desc.Format!=b->desc.Format||
       src->Type!=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX||dst->Type!=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX||
       !sparse_copy_extent(a,src->SubresourceIndex,&sw,&sh)||!sparse_copy_extent(b,dst->SubresourceIndex,&dw,&dh)){l->error=E_NOTIMPL;return;}
    UINT sx=box?box->left:0,sy=box?box->top:0,right=box?box->right:sw,bottom=box?box->bottom:sh;
    UINT block,element,tw,th;
    if(!wh_st_format(a->desc.Format,&block,&element,&tw,&th)||
       (box&&(box->front||box->back!=1))||right<=sx||bottom<=sy||
       !region_fits(sx,sy,right-sx,bottom-sy,sw,sh)||!region_fits(x,y,right-sx,bottom-sy,dw,dh)||
       sx%block||sy%block||x%block||y%block){l->error=E_INVALIDARG;return;}
    UINT w=right-sx,h=bottom-sy;
    if((w%block&&(right!=sw||x+w!=dw))||(h%block&&(bottom!=sh||y+h!=dh))){l->error=E_INVALIDARG;return;}
    uint64_t words[6]={WH_SPARSE_IMAGE_COPY_OP,b->id,a->id,
        (uint64_t)dst->SubresourceIndex|((uint64_t)src->SubresourceIndex<<32),
        region_words(sx,sy,w,h),region_words(x,y,0,0)};
    image_record(l,b,a,words,D3D12_RESOURCE_STATE_COPY_DEST,D3D12_RESOURCE_STATE_COPY_DEST);
}
static void copy_reserved_texture(List *l,const D3D12_TEXTURE_COPY_LOCATION *dst,UINT x,UINT y,
    const D3D12_TEXTURE_COPY_LOCATION *src,const D3D12_BOX *region){
    const int upload=src->Type==D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT;
    const D3D12_TEXTURE_COPY_LOCATION *linear=upload?src:dst,*sub=upload?dst:src;
    Resource *im=(Resource*)sub->pResource,*buf=(Resource*)linear->pResource;
    if(!im->sparse_texture||!sparse_copy_buffer(buf,upload)||
       linear->Type!=D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT||sub->Type!=D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX||
       sub->SubresourceIndex>=im->sparse_texture->layers*im->sparse_texture->mips){l->error=E_NOTIMPL;return;}
    UINT mip=sub->SubresourceIndex%im->desc.MipLevels;
    UINT w=wh_st_dim((UINT)im->desc.Width,mip),h=wh_st_dim(im->desc.Height,mip),block,element,tw,th;
    const D3D12_PLACED_SUBRESOURCE_FOOTPRINT *p=&linear->PlacedFootprint;
    const D3D12_SUBRESOURCE_FOOTPRINT *f=&p->Footprint;
    if(!wh_st_format(im->desc.Format,&block,&element,&tw,&th)||
       f->Format!=im->desc.Format||!f->Width||!f->Height||f->Width>16384||f->Height>16384||f->Depth!=1||
       p->Offset%512||!f->RowPitch||f->RowPitch%256||
       (region&&(region->front||region->back!=1))){
        l->error=E_INVALIDARG;return;
    }
    UINT fw=f->Width,fh=f->Height;
    // GetCopyableFootprints can expose block-rounded edge dimensions.
    if(fw==wh_st_ceil(w,block)*block)fw=w;
    if(fh==wh_st_ceil(h,block)*block)fh=h;
    UINT sw=upload?fw:w,sh=upload?fh:h,dw=upload?w:fw,dh=upload?h:fh;
    UINT sx=region?region->left:0,sy=region?region->top:0;
    UINT right=region?region->right:sw,bottom=region?region->bottom:sh;
    if(right<=sx||bottom<=sy||right>sw||bottom>sh||
       !region_fits(x,y,right-sx,bottom-sy,dw,dh)||
       sx%block||sy%block||x%block||y%block){l->error=E_INVALIDARG;return;}
    UINT cw=right-sx,ch=bottom-sy;
    if((cw%block&&(right!=sw||x+cw!=dw))||(ch%block&&(bottom!=sh||y+ch!=dh))){
        l->error=E_INVALIDARG;return;
    }
    uint64_t row=(uint64_t)wh_st_ceil(f->Width,block)*element;
    if(row>f->RowPitch||!range(buf,p->Offset,(uint64_t)f->RowPitch*(wh_st_ceil(f->Height,block)-1)+row)){l->error=E_INVALIDARG;return;}
    UINT bx=upload?sx:x,by=upload?sy:y,ix=upload?x:sx,iy=upload?y:sy;
    uint64_t at=p->Offset+(uint64_t)(by/block)*f->RowPitch+(uint64_t)(bx/block)*element;
    if(at%(element>4?element:4)){l->error=E_NOTIMPL;return;}
    uint64_t words[6]={WH_SPARSE_TEXTURE_COPY_OP,im->id,buf->id,at,
        ((uint64_t)(sub->SubresourceIndex|((UINT)upload<<31))<<32)|f->RowPitch,
        region_words(ix,iy,cw,ch)};
    D3D12_RESOURCE_STATES state=upload?D3D12_RESOURCE_STATE_COPY_DEST:D3D12_RESOURCE_STATE_COPY_SOURCE;
    image_record(l,im,buf,words,state,state);
}
static void WINAPI copy_texture(List *l,const D3D12_TEXTURE_COPY_LOCATION *dst,UINT x,UINT y,UINT z,const D3D12_TEXTURE_COPY_LOCATION *src,const D3D12_BOX *region){
    if(!src||!dst||z){l->error=E_NOTIMPL;return;}
    Resource *a=(Resource *)src->pResource,*b=(Resource *)dst->pResource;
    if(!child(a?&a->obj:NULL,l->obj.parent,RES)||!child(b?&b->obj:NULL,l->obj.parent,RES)||a==b){l->error=E_INVALIDARG;return;}
    if((a->sparse_texture||b->sparse_texture)&&src->Type==D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX&&
       dst->Type==D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX){copy_sparse_images(l,dst,x,y,src,region);return;}
    if(a->sparse_texture||b->sparse_texture){copy_reserved_texture(l,dst,x,y,src,region);return;}
    if(a->desc.Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE1D||b->desc.Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE1D){if(y){l->error=E_INVALIDARG;return;}copy_line(l,dst,x,src,region);return;}
    if(x||y||region||native_bc_desc(&a->desc)||native_bc_desc(&b->desc)){copy_rect_2d(l,dst,x,y,src,region);return;}
    /* Keep previously qualified full XG copies, including different base
     * dimensions with matching selected mips. Only redirect native planes. */
    UINT sw=0,sh=0,dw=0,dh=0;
    if(src->Type==D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX&&
       dst->Type==D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX&&
       region_image(a,src->SubresourceIndex,&sw,&sh)&&region_image(b,dst->SubresourceIndex,&dw,&dh)&&
       (sw!=dw||sh!=dh||subresource_plane(&a->desc)!=subresource_plane(&b->desc))){
        copy_rect_2d(l,dst,x,y,src,NULL);return;
    }
    if(src->Type==D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT&&dst->Type==D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX&&
       region_image(b,dst->SubresourceIndex,&dw,&dh)&&
       (src->PlacedFootprint.Footprint.Width!=dw||src->PlacedFootprint.Footprint.Height!=dh)){
        copy_rect_2d(l,dst,x,y,src,NULL);return;
    }
    if(dst->Type==D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT&&src->Type==D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX&&
       region_image(a,src->SubresourceIndex,&sw,&sh)&&
       (dst->PlacedFootprint.Footprint.Width!=sw||dst->PlacedFootprint.Footprint.Height!=sh)){
        copy_rect_2d(l,dst,x,y,src,NULL);return;
    }
    if(subresource_plane(&a->desc)||subresource_plane(&b->desc)){copy_mip_plane(l,dst,src);return;}
    if((a->desc.Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D&&a->desc.DepthOrArraySize>1)||
       (b->desc.Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D&&b->desc.DepthOrArraySize>1)){l->error=E_NOTIMPL;return;}
    if(src->Type==D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX&&src->SubresourceIndex==0&&(a->desc.Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D||a->desc.Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE3D)){
        if(dst->Type==D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT){
            const D3D12_PLACED_SUBRESOURCE_FOOTPRINT *p=&dst->PlacedFootprint;
            if((b->heap.Type!=D3D12_HEAP_TYPE_READBACK&&!b->placed)||!texture_footprint(a,b,p)){l->error=E_INVALIDARG;return;}
            uint64_t words[6]={2,a->id,b->id,p->Offset,p->Footprint.RowPitch,0};
            image_record(l,a,b,words,D3D12_RESOURCE_STATE_COPY_SOURCE,D3D12_RESOURCE_STATE_COPY_SOURCE);return;
        }
        if(dst->Type==D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX&&dst->SubresourceIndex==0&&b->desc.Dimension==a->desc.Dimension&&b->desc.DepthOrArraySize==a->desc.DepthOrArraySize&&
           a->desc.Format==b->desc.Format&&a->desc.Width==b->desc.Width&&a->desc.Height==b->desc.Height&&a->desc.SampleDesc.Count==b->desc.SampleDesc.Count){
            uint64_t words[6]={5,b->id,a->id,0,0,0};
            image_record(l,b,a,words,D3D12_RESOURCE_STATE_COPY_DEST,D3D12_RESOURCE_STATE_COPY_DEST);return;
        }
    }
    if(src->Type==D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT&&dst->Type==D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX&&dst->SubresourceIndex==0&&(b->desc.Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D||b->desc.Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE3D)){
        const D3D12_PLACED_SUBRESOURCE_FOOTPRINT *p=&src->PlacedFootprint;
        if((a->heap.Type!=D3D12_HEAP_TYPE_UPLOAD&&!a->placed)||!texture_footprint(b,a,p)){l->error=E_INVALIDARG;return;}
        uint64_t words[6]={4,b->id,a->id,p->Offset,p->Footprint.RowPitch,0};
        image_record(l,b,a,words,D3D12_RESOURCE_STATE_COPY_DEST,D3D12_RESOURCE_STATE_COPY_DEST);return;
    }
    l->error=E_NOTIMPL;
}
/* CopyResource operates on the whole image, not one array slice. */
static void WINAPI copy_resource(List *l,Resource *dst,Resource *src){
    Device *d=l->obj.parent;
    if(child(dst?&dst->obj:NULL,d,RES)&&child(src?&src->obj:NULL,d,RES)&&dst!=src&&
       dst->desc.Dimension==D3D12_RESOURCE_DIMENSION_BUFFER&&src->desc.Dimension==D3D12_RESOURCE_DIMENSION_BUFFER){
        if(dst->desc.Width!=src->desc.Width){l->error=E_INVALIDARG;return;}
        copy_buffer(l,dst,0,src,0,src->desc.Width);return;
    }
    if(child(dst?&dst->obj:NULL,d,RES)&&child(src?&src->obj:NULL,d,RES)&&dst!=src&&(dst->sparse_texture||src->sparse_texture)){
        if(dst->desc.Width!=src->desc.Width||dst->desc.Height!=src->desc.Height||
           dst->desc.Format!=src->desc.Format||dst->desc.MipLevels!=src->desc.MipLevels||
           dst->desc.DepthOrArraySize!=src->desc.DepthOrArraySize){l->error=E_INVALIDARG;return;}
        UINT sw=0,sh=0,dw=0,dh=0;
        UINT n=src->desc.MipLevels*src->desc.DepthOrArraySize;
        if(!n||!sparse_copy_extent(src,n-1,&sw,&sh)||!sparse_copy_extent(dst,n-1,&dw,&dh)){l->error=E_NOTIMPL;return;}
        uint64_t words[6]={WH_SPARSE_IMAGE_COPY_OP,dst->id,src->id,UINT64_MAX,0,0};
        image_record(l,dst,src,words,D3D12_RESOURCE_STATE_COPY_DEST,D3D12_RESOURCE_STATE_COPY_DEST);return;
    }
    if(!child(dst?&dst->obj:NULL,d,RES)||!child(src?&src->obj:NULL,d,RES)||dst==src||dst->sparse_texture||src->sparse_texture||
       (dst->desc.Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE1D&&!subresource_plane(&dst->desc)&&
        (dst->desc.Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE2D||(dst->desc.DepthOrArraySize<=1&&!retail_linear_desc(&dst->desc)&&!retail_linear_desc(&src->desc))||dst->desc.MipLevels!=1))||
       src->desc.Dimension!=dst->desc.Dimension||src->desc.DepthOrArraySize!=dst->desc.DepthOrArraySize||
       dst->desc.MipLevels!=src->desc.MipLevels||dst->desc.SampleDesc.Count!=1||src->desc.SampleDesc.Count!=1||
       dst->desc.Format!=src->desc.Format||dst->desc.Width!=src->desc.Width||dst->desc.Height!=src->desc.Height){l->error=E_NOTIMPL;return;}
    uint64_t words[6]={5,dst->id,src->id,0,0,0};
    image_record(l,dst,src,words,D3D12_RESOURCE_STATE_COPY_DEST,D3D12_RESOURCE_STATE_COPY_DEST);
}
/* Full typed color resolve through the ordered native image batch. */
static void WINAPI resolve_subresource(List *l,Resource *dst,UINT dst_sub,Resource *src,UINT src_sub,DXGI_FORMAT format){
    Device *d=l->obj.parent;
    if(!child(dst?&dst->obj:NULL,d,RES)||!child(src?&src->obj:NULL,d,RES)||dst==src||dst_sub||src_sub||
       dst->desc.Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE2D||!retail_msaa_desc(&src->desc)||!texture_desc(&dst->desc)||src->desc.Format!=format||dst->desc.Format!=format||
       src->desc.Width!=dst->desc.Width||src->desc.Height!=dst->desc.Height||dst->desc.DepthOrArraySize!=1||src->xg_addressed||dst->xg_addressed){l->error=E_INVALIDARG;return;}
    uint64_t words[6]={7,dst->id,src->id,0,0,0};
    image_record(l,dst,src,words,D3D12_RESOURCE_STATE_RESOLVE_DEST,D3D12_RESOURCE_STATE_RESOLVE_DEST);
}
static UINT recorded_state(Resource *r,Resource **resources,D3D12_RESOURCE_STATES *states,size_t *used){
    size_t i=0;while(i<*used&&resources[i]!=r)i++;
    if(i==*used){if(*used==256)fatal("too many input resources");resources[i]=r;states[i]=r->state;(*used)++;}
    return states[i];
}
static void validate_input_binding(const InputBinding *b,UINT required,Resource **resources,D3D12_RESOURCE_STATES *states,size_t *used){
    Resource *r=b->resource;
    if(!input_buffer(r)||r->mapped||!resource_resident(r)||!range(r,b->offset,b->bytes))fatal("input buffer ownership or range changed");
    UINT state=recorded_state(r,resources,states,used);
    if(state!=D3D12_RESOURCE_STATE_COMMON&&(state&required)!=required)fatal("input buffer state mismatch");
}
static size_t validate_images(UINT count,List *const *lists,Resource **resources,D3D12_RESOURCE_STATES *states){
    size_t used=0,n=0;
    for(UINT i=0;i<count;i++)for(unsigned j=0;j<lists[i]->ordered_count;j++){
        List *l=lists[i];unsigned index=l->ordered[j];
        if(index>=64&&index<128){
            if(index-64>=l->dispatch_count)fatal("invalid compute operation order");
            TypedDispatch *t=l->dispatches[index-64].typed;
            if(t&&t->indirect_args){
                Resource *operands[2]={t->indirect_args,t->indirect_count};
                for(unsigned q=0;q<2;q++)if(operands[q]){
                    Resource *r=operands[q];uint64_t at=q?t->count_offset:t->argument_offset;
                    uint64_t bytes=q?4:(uint64_t)(t->max_count-1)*t->stride+12;
                    if(!indirect_operand(l->obj.parent,r,at,bytes))fatal("indirect operand ownership changed");
                    UINT state=recorded_state(r,resources,states,&used);
                    if(!(state&D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT))fatal("indirect operand state mismatch");
                }
            }
            if(t)for(unsigned slot=0;slot<32;slot++)if(t->images[slot]){
                Resource *r=t->images[slot];size_t k=0;while(k<used&&resources[k]!=r)k++;
                if(k==used){if(used==256)fatal("too many typed image resources");resources[used]=r;states[used++]=r->state;}
                if(r->mapped||!resource_resident(r)||r->backing||r->retail_addressed||r->xg_addressed||r->attachment_addressed)
                    fatal("typed compute resource ownership changed");
                if(t->uniform_mask&(1u<<slot)){
                    // Native default buffers in COMMON may promote for CBV reads.
                    if(!r->placed||r->reserved||r->desc.Dimension!=D3D12_RESOURCE_DIMENSION_BUFFER||
                       (states[k]!=D3D12_RESOURCE_STATE_COMMON&&!(states[k]&D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER)))
                        fatal("typed compute CBV state mismatch");
                }else if(t->write_mask&(1u<<slot)){
                    if(states[k]!=D3D12_RESOURCE_STATE_UNORDERED_ACCESS)fatal("typed compute UAV state mismatch");
                }else if(!(states[k]&D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE)||
                    (states[k]&~(D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE|D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE)))
                    fatal("typed compute SRV state mismatch");
            }
            continue;
        }
        if(index<128||index>=192)continue;
        if(index-128>=l->image_count)fatal("invalid image operation order");
        ImageOp *op=&l->images[index-128];size_t k=0;
        while(k<used&&resources[k]!=op->image)k++;
        if(k==used){if(used==256)fatal("too many image resources");resources[used]=op->image;states[used++]=op->image->state;}
        if(!op->words[0]&&op->words[1]==WIRE_GLOBAL_BARRIER&&!enhanced_metadata(op))
            fatal("slot 146 resource ownership changed");
        if(states[k]!=op->before||(op->buffer&&(op->buffer->mapped||!resource_resident(op->buffer))))fatal("image state or mapping mismatch");
        if(op->words[0]&&((op->image->attachment_addressed&&!addressed_attachment_execution(op->image))||
            (op->buffer&&op->buffer->attachment_addressed&&!addressed_attachment_execution(op->buffer))))fatal("addressed attachment execution ownership changed");
        if(op->words[0]==6){
            Resource *r=op->buffer;
            if(!r||r->desc.Dimension!=D3D12_RESOURCE_DIMENSION_BUFFER||!backing_live(r)||
               (r->state!=D3D12_RESOURCE_STATE_COMMON&&!(r->state&D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE)))fatal("retail graphics SRV state or backing mismatch");
        }
        if(op->words[0]==WH_INPUT_IMAGE_OP){
            InputSnapshot *s=op->input;
            if(!s||!op->pipeline||!op->pipeline->retail_raster||
               s->draw.pipeline!=(s->variant?s->variant:op->pipeline->id)||
               s->draw.image!=op->image->id||!barrier_image_owned(op->image))fatal("invalid input draw snapshot");
            if(s->indirect_args){
                const UINT record=s->bindings.index.resource?20:16;
                Resource *operands[2]={s->indirect_args,s->indirect_count};
                for(unsigned q=0;q<2;q++)if(operands[q]){
                    Resource *r=operands[q];uint64_t at=q?s->count_offset:s->argument_offset;
                    uint64_t bytes=q?4:(uint64_t)(s->max_count-1)*s->stride+record;
                    if(!indirect_operand(l->obj.parent,r,at,bytes))fatal("indirect graphics operand ownership changed");
                    if(!(recorded_state(r,resources,states,&used)&D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT))
                        fatal("indirect graphics operand state mismatch");
                }
            }
            if(s->extra_count!=op->pipeline->extra_count)fatal("MRT snapshot count mismatch");
            for(UINT slot=0;slot<s->extra_count;slot++)if(!barrier_image_owned(s->extra[slot])||recorded_state(s->extra[slot],resources,states,&used)!=D3D12_RESOURCE_STATE_RENDER_TARGET)fatal("MRT state or ownership mismatch");
            if(s->depth&&(!native_depth_owned(s->depth)||recorded_state(s->depth,resources,states,&used)!=D3D12_RESOURCE_STATE_DEPTH_WRITE))
                fatal("depth attachment state or ownership mismatch");
            for(unsigned slot=0;slot<32;slot++)if(s->bindings.vertices[slot].resource)
                validate_input_binding(&s->bindings.vertices[slot],D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER,resources,states,&used);
            if(s->bindings.index.resource)
                validate_input_binding(&s->bindings.index,D3D12_RESOURCE_STATE_INDEX_BUFFER,resources,states,&used);
            for(UINT slot=0;slot<s->table_count;slot++){
                GraphicsTableRow *t=&s->table[slot];Resource *r=t->resource;
                if(t->kind==3||t->kind==6){if(r)fatal("invalid scalar graphics snapshot");continue;}
                UINT required=(t->kind==4||t->kind==5)?D3D12_RESOURCE_STATE_UNORDERED_ACCESS:t->kind==0?D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER:
                    ((t->stages&2?D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE:0)|(t->stages&32?D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE:0));
                if(t->kind==2||t->kind==5){
                    if(!(t->kind==2&&r&&r->sparse_texture&&r->desc.DepthOrArraySize==1&&
                         t->offset<r->desc.MipLevels&&t->bytes&&t->bytes<=r->desc.MipLevels-t->offset)&&
                        !barrier_image_owned(r))fatal("table image ownership changed");
                }
                else if(!input_buffer(r)||r->mapped||!resource_resident(r)||!range(r,t->offset,t->bytes))fatal("table buffer ownership changed");
                UINT state=recorded_state(r,resources,states,&used);
                if((t->kind==4||t->kind==5)?state!=required:(state!=D3D12_RESOURCE_STATE_COMMON&&(state&required)!=required))fatal("graphics table resource state mismatch");
            }
        }
        if(op->words[0]==WH_DEPTH_CLEAR_OP&&!native_depth_owned(op->image))fatal("depth clear ownership changed");
        if(op->words[0]==WH_INPUT_IMAGE_OP&&op->pipeline&&op->pipeline->raw_pair){
            if(op->input->draw.root_count||op->input->variant||op->pipeline->id||
               wh_raster_root_recording_profile(op->pipeline->root,NULL,NULL,NULL,NULL,1)<0)
                fatal("invalid raw observation snapshot");
        }else if(op->words[0]==12||op->words[0]==WH_INPUT_IMAGE_OP){
            unsigned kinds[32],visibility[32];
            unsigned count=op->pipeline?wh_retail_raster_roots(op->pipeline->root,kinds,visibility):0,bound=0;
            if(!op->pipeline||!wh_retail_raster_candidate(op->pipeline->root))fatal("invalid multi-root draw signature");
            for(unsigned slot=0;slot<count;slot++){
                Resource *r=op->graphics.views[slot];if(!r)continue;bound++;
                size_t sr=0;while(sr<used&&resources[sr]!=r)sr++;
                if(sr==used){if(used==256)fatal("too many multi-root resources");resources[used]=r;states[used++]=r->state;}
                UINT state=states[sr];
                UINT required=kinds[slot]==4?D3D12_RESOURCE_STATE_UNORDERED_ACCESS:
                    kinds[slot]==2?D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER:
                    visibility[slot]==5?D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE:
                    visibility[slot]==1?D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE:
                    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE|D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
                if(r->mapped||!resource_resident(r)||!backing_live(r)||r->reserved||r->desc.Dimension!=D3D12_RESOURCE_DIMENSION_BUFFER||
                    (kinds[slot]==4?(state!=required||!op->input||r->backing||!(r->desc.Flags&D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)):
                    (state!=D3D12_RESOURCE_STATE_COMMON&&(state&required)!=required)))fatal("multi-root resource state or backing mismatch");
            }
            if(bound!=(op->input?op->input->draw.root_count:op->words[5]))fatal("multi-root binding count mismatch");
        }
        if(op->words[0]==5||op->words[0]==7||op->words[0]==10||op->words[0]==15||op->words[0]==18){
            Resource *src=op->buffer;if(!src)fatal("missing source image");size_t s=0;while(s<used&&resources[s]!=src)s++;
            if(s==used){if(used==256)fatal("too many image resources");resources[used]=src;states[used++]=src->state;}
            if(states[s]!=(op->words[0]==7?D3D12_RESOURCE_STATE_RESOLVE_SOURCE:D3D12_RESOURCE_STATE_COPY_SOURCE))fatal("source image state mismatch");
        }
        if(op->words[0]==WH_SPARSE_IMAGE_COPY_OP){
            Resource *src=op->buffer;
            UINT sw=0,sh=0,dw=0,dh=0;
            UINT ss=(UINT)(op->words[3]>>32),ds=(UINT)op->words[3];
            if(ss==UINT32_MAX&&ds==UINT32_MAX){ss=0;ds=0;}
            if(!src||src==op->image||(!src->sparse_texture&&!op->image->sparse_texture)||
               !sparse_copy_extent(src,ss,&sw,&sh)||!sparse_copy_extent(op->image,ds,&dw,&dh)||
               src->desc.Format!=op->image->desc.Format||
               (recorded_state(src,resources,states,&used)&D3D12_RESOURCE_STATE_COPY_SOURCE)!=D3D12_RESOURCE_STATE_COPY_SOURCE)
                fatal("sparse image copy ownership or state changed");
        }
        if(op->words[0]==WH_SPARSE_TEXTURE_COPY_OP){
            int upload=(int)(op->words[4]>>63);
            if(!op->image->sparse_texture||!sparse_copy_buffer(op->buffer,upload))fatal("reserved texture transfer ownership changed");
            UINT state=recorded_state(op->buffer,resources,states,&used);
            UINT required=upload?D3D12_RESOURCE_STATE_COPY_SOURCE:D3D12_RESOURCE_STATE_COPY_DEST;
            if((state&required)!=required)fatal("reserved texture staging state mismatch");
        }
        if(op->words[0]==16||op->words[0]==17){
            Resource *buf=op->buffer;
            if(!buf||buf->desc.Dimension!=D3D12_RESOURCE_DIMENSION_BUFFER||buf->reserved||buf->mapped||buf->backing||
               buf->retail_addressed||!resource_resident(buf))fatal("rectangular staging ownership changed");
            UINT required=op->words[0]==17?D3D12_RESOURCE_STATE_COPY_SOURCE:D3D12_RESOURCE_STATE_COPY_DEST;
            UINT state=recorded_state(buf,resources,states,&used);
            if((state&required)!=required&&state!=D3D12_RESOURCE_STATE_COMMON)fatal("rectangular staging state mismatch");
        }
        states[k]=op->after;if(op->words[0]&&++n>256)fatal("image batch limit");
    }
    return used;
}
static size_t record_size(unsigned kind){return kind==38?24:kind==21?48:40;}
/* Dense, subresource-scoped lease. No native image is treated as a direct
 * CPU alias. Keep the same backing projection pinned for original bytes,
 * readback and publication, preserving all unmapped padding. */
static HRESULT sync_xg_mip(Resource *r,UINT sub,int download){
    if(!r||!r->xg_addressed||!typed_mip_plane(&r->desc)||sub>=(UINT)r->desc.MipLevels*r->desc.DepthOrArraySize)return E_INVALIDARG;
    uint8_t input[12],span[16];wh_put64(input,r->id);wh_put32(input+8,sub);
    HRESULT hr=status(wh_rpc_call(&r->obj.parent->rpc,95,input,sizeof(input),span,sizeof(span)));
    if(FAILED(hr))return hr;
    uint64_t offset=wh_get64(span),bytes=wh_get64(span+8);
    if(!bytes||bytes>16u*1024*1024-WH_PAGE||offset>r->xg_bytes||bytes>r->xg_bytes-offset)return E_INVALIDARG;
    uint8_t *packet=malloc((size_t)bytes+12);if(!packet)return E_OUTOFMEMORY;
    memcpy(packet,input,12);
    WhBacking lease={0};WhBackingRun runs[WH_MAX_RUNS];uint32_t count=WH_MAX_RUNS;
    hr=project_retail(r,offset,bytes,&lease,runs,&count);
    if(FAILED(hr)){free(packet);return hr;}
    NoteWrite note=lease.module?(NoteWrite)(Slot)GetProcAddress(lease.module,"TuxBoxNotePhysicalWrite"):NULL;
    if(download&&lease.module&&!note)hr=E_NOTIMPL;
    uint64_t pos=0;
    for(uint32_t i=0;SUCCEEDED(hr)&&i<count;i++){
        SIZE_T actual=0;
        if(!runs[i].bytes||runs[i].bytes>bytes-pos||!writable_run(runs[i].address,runs[i].bytes)||
           !ReadProcessMemory(GetCurrentProcess(),(const void *)(uintptr_t)runs[i].address,packet+12+pos,(SIZE_T)runs[i].bytes,&actual)||actual!=runs[i].bytes){hr=E_ACCESSDENIED;break;}
        pos+=actual;
    }
    if(SUCCEEDED(hr)&&pos!=bytes)hr=E_FAIL;
    if(SUCCEEDED(hr)){
        /* packet is private until a successful full response; publication
         * into projected title pages below is gated on SUCCEEDED(hr). */
        if(download)hr=status(wh_rpc_call_private(&r->obj.parent->rpc,97,packet,(SIZE_T)bytes+12,packet+12,(SIZE_T)bytes));
        else hr=status(wh_rpc_call(&r->obj.parent->rpc,96,packet,(SIZE_T)bytes+12,NULL,0));
    }
    if(download){
        pos=0;
        for(uint32_t i=0;SUCCEEDED(hr)&&i<count;i++){
            SIZE_T actual=0;
            if(!writable_run(runs[i].address,runs[i].bytes)){hr=E_ACCESSDENIED;break;}
            BOOL ok=WriteProcessMemory(GetCurrentProcess(),(void *)(uintptr_t)runs[i].address,packet+12+pos,(SIZE_T)runs[i].bytes,&actual);
            if(actual>runs[i].bytes){hr=E_FAIL;break;}
            if(note&&actual)note(r->guest_va+offset+pos,actual);
            if(!ok||actual!=runs[i].bytes){hr=E_FAIL;break;}
            pos+=actual;
        }
        if(SUCCEEDED(hr)&&pos!=bytes)hr=E_FAIL;
    }
    wh_backing_release(&lease);free(packet);
    if(SUCCEEDED(hr))fprintf(stderr,"G05 GUEST_MIP_PROJECTION subresource=%u bytes=%llu download=%d\n",sub,(unsigned long long)bytes,download);
    return hr;
}
static HRESULT sync_xg_texture(Resource *r,int download){
    if(r&&r->xg_addressed&&typed_mip_plane(&r->desc)){
        for(UINT sub=0;sub<(UINT)r->desc.MipLevels*r->desc.DepthOrArraySize;sub++){
            HRESULT hr=sync_xg_mip(r,sub,download);if(FAILED(hr))return hr;
        }
        return S_OK;
    }
    if(!r||!r->xg_addressed||(!retail_xg_desc(&r->desc)&&!retail_microtile_execution_desc(&r->desc)))return E_INVALIDARG;
    const int microtile=retail_microtile_execution_desc(&r->desc);
    const size_t bytes=(size_t)r->xg_bytes;uint8_t *packet=malloc(bytes+8);if(!packet)return E_OUTOFMEMORY;
    const int line=retail_linear_desc(&r->desc);
    const int padded=microtile||line||bytes==4096||(r->desc.Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D&&r->desc.DepthOrArraySize>1);
    wh_put64(packet,r->id);HRESULT hr=S_OK;
    if(download&&!padded){hr=status(wh_rpc_call_private(&r->obj.parent->rpc,70,packet,8,packet+8,bytes));if(FAILED(hr)){free(packet);return hr;}}
    WhBacking lease={0};WhBackingRun runs[WH_MAX_RUNS];uint32_t count=WH_MAX_RUNS;
    hr=project_retail(r,0,bytes,&lease,runs,&count);
    if(FAILED(hr)){free(packet);return hr;}
    NoteWrite note=lease.module?(NoteWrite)(Slot)GetProcAddress(lease.module,"TuxBoxNotePhysicalWrite"):NULL;
    if(download&&lease.module&&!note)hr=E_NOTIMPL;
    size_t projected=0;
    for(uint32_t i=0;SUCCEEDED(hr)&&i<count;i++){
        if(!runs[i].bytes||runs[i].bytes>bytes-projected||!writable_run(runs[i].address,runs[i].bytes)){hr=E_ACCESSDENIED;break;}
        projected+=(size_t)runs[i].bytes;
    }
    if(projected!=bytes)hr=E_FAIL;
    /* Partial tile writeback must preserve padding. Read the original tile
       under the same projection lease, then retile the native texel into it. */
    if(SUCCEEDED(hr)&&download&&padded){
        size_t pos=0;
        for(uint32_t i=0;SUCCEEDED(hr)&&i<count;i++){
            SIZE_T actual=0;
            if(!ReadProcessMemory(GetCurrentProcess(),(const void *)(uintptr_t)runs[i].address,packet+8+pos,(SIZE_T)runs[i].bytes,&actual)||actual!=runs[i].bytes){hr=E_FAIL;break;}
            pos+=actual;
        }
        if(SUCCEEDED(hr)&&pos==bytes)hr=status(wh_rpc_call_private(&r->obj.parent->rpc,microtile?90:line?78:70,packet,bytes+8,packet+8,bytes));
        else if(SUCCEEDED(hr))hr=E_FAIL;
    }
    size_t pos=0;
    for(uint32_t i=0;SUCCEEDED(hr)&&i<count;i++){
        if(!runs[i].bytes||runs[i].bytes>bytes-pos){hr=E_FAIL;break;}
        SIZE_T actual=0;BOOL ok;
        if(download){
            if(!writable_run(runs[i].address,runs[i].bytes)){hr=E_ACCESSDENIED;break;}
            ok=WriteProcessMemory(GetCurrentProcess(),(void *)(uintptr_t)runs[i].address,packet+8+pos,(SIZE_T)runs[i].bytes,&actual);
            if(actual>runs[i].bytes){hr=E_FAIL;break;}if(note&&actual)note(r->guest_va+pos,actual);
        }else ok=ReadProcessMemory(GetCurrentProcess(),(const void *)(uintptr_t)runs[i].address,packet+8+pos,(SIZE_T)runs[i].bytes,&actual);
        if(!ok||actual!=runs[i].bytes){hr=E_FAIL;break;}pos+=actual;
    }
    wh_backing_release(&lease);
    if(SUCCEEDED(hr)&&pos!=bytes)hr=E_FAIL;
    if(SUCCEEDED(hr)&&!download)hr=status(wh_rpc_call(&r->obj.parent->rpc,microtile?89:line?77:69,packet,bytes+8,NULL,0));
    free(packet);return hr;
}
/* A timestamp batch with no external consumers can publish final mirror bytes after retirement
 * only when every overlapping physical interval refers to the same
 * logical mirror bytes. Otherwise replaying final mirrors would reorder
 * physical aliases. Guest CPU access/remapping is externally serialized. */
static int timestamp_native_operand(const Resource *r){
    return !r||(!r->backing&&!r->retail_addressed&&!r->xg_addressed&&!r->attachment_addressed);
}
static void preflight_timestamp_backings(UINT count,List *const *lists){
    WhTimestampProjection plan={0};
    for(UINT i=0;i<count;i++)for(unsigned j=0;j<lists[i]->timestamp_count;j++){
        TimestampOp *op=&lists[i]->timestamps[j];
        if(!op->dst||!op->dst->backing)continue;
        WhBacking lease={0};WhBackingRun runs[WH_MAX_RUNS];uint32_t n=WH_MAX_RUNS;
        uint64_t bytes=ordered_write_bytes(op);
        if(op->dst->virtual_dword.module){
            /* The lease owns this private CPU interval until mirror
             * destruction. Project only identity for alias validation;
             * never pass it to the physical read/write paths. */
            if(op->heap||bytes!=4||!backing_live(op->dst)||!range(op->dst,op->offset,bytes)||op->offset%4){
                wh_timestamp_projection_clear(&plan);fatal("invalid virtual DWORD projection");
            }
            n=1;runs[0]=(WhBackingRun){op->dst->virtual_dword.base+op->offset,bytes};
        }else if(FAILED(writable_projection(op->dst,op->offset,bytes,&lease,runs,&n))){
            wh_timestamp_projection_clear(&plan);fatal("invalid timestamp backing projection");
        }
        uint64_t pos=0;int valid=n>0&&n<=WH_MAX_RUNS;
        for(uint32_t k=0;valid&&k<n;k++){
            if(!runs[k].bytes||runs[k].bytes>bytes-pos){valid=0;break;}
            valid=wh_timestamp_projection_add_aligned(&plan,(WhTimestampRange){
                runs[k].address,runs[k].bytes,op->dst->id,op->offset+pos},op->heap?8:4);
            pos+=runs[k].bytes;
        }
        wh_backing_release(&lease);
        if(!valid||pos!=bytes){
            wh_timestamp_projection_clear(&plan);fatal("timestamp backing projection exceeds bounds");
        }
    }
    int valid=wh_timestamp_projection_validate(&plan);
    wh_timestamp_projection_clear(&plan);
    if(!valid)fatal("aliased timestamp backing ranges unsupported");
}
/* A dependent external copy must see the latest CPU-visible backing,
 * including timestamp results from another mirror. Preflight every copy
 * projection before any work. The scheduler serializes guest queue calls;
 * CPU access/remapping still requires external synchronization. */
static void preflight_timestamp_copies(UINT count,List *const *lists){
    for(UINT i=0;i<count;i++)for(unsigned j=0;j<lists[i]->count;j++){
        Copy *c=&lists[i]->copies[j];
        if(!c->src->backing&&!c->dst->backing)continue;
        if(!backing_live(c->src)||!backing_live(c->dst)||
           c->n>(WH_MAX_RUNS-1)*WH_PAGE)fatal("invalid timestamp copy backing");
        WhBacking src_lease={0},dst_lease={0};
        WhBackingRun src[WH_MAX_RUNS],dst[WH_MAX_RUNS];
        uint32_t ns=WH_MAX_RUNS,nd=WH_MAX_RUNS;
        HRESULT hr=S_OK;
        if(c->src->backing){
            hr=project_virtual(c->src,c->so,c->n,&src_lease,src,&ns);
            for(uint32_t k=0;SUCCEEDED(hr)&&k<ns;k++)
                if(!accessible_run(src[k].address,src[k].bytes,0))hr=E_ACCESSDENIED;
        }
        if(SUCCEEDED(hr)&&c->dst->backing)hr=writable_projection(c->dst,c->doff,c->n,&dst_lease,dst,&nd);
        if(SUCCEEDED(hr)&&c->src->backing&&c->dst->backing)
            for(uint32_t a=0;a<ns;a++)for(uint32_t b=0;b<nd;b++)
                if(src[a].address<dst[b].address+dst[b].bytes&&dst[b].address<src[a].address+src[a].bytes)
                    hr=E_INVALIDARG;
        wh_backing_release(&src_lease);wh_backing_release(&dst_lease);
        if(FAILED(hr))fatal("invalid or overlapping external timestamp copy projection");
    }
}
static void flush_timestamp_rows(Device *d,uint8_t *packet,size_t *rows){
    if(*rows&&wh_rpc_call(&d->rpc,40,packet,*rows*56,NULL,0))fatal("native timestamp segment failed");
    *rows=0;
}
/* Split only at CPU-visible dependency boundaries. Native-only rows
 * remain batched, including writes preceding a resolve. Each segment
 * is host-preflighted; an error is fatal, not an atomic rollback of
 * earlier completed segments. */
static void execute_timestamp_copy_segments(Queue *queue,UINT count,List *const *lists,size_t capacity,int has_wait){
    Device *d=queue->obj.parent;
    if((!capacity&&!has_wait)||capacity>6464)fatal("invalid timestamp segment capacity");
    uint8_t *packet=calloc(capacity?capacity:1,56);
    if(!packet)fatal("timestamp segment allocation");
    size_t rows=0,scratch_size=0;unsigned writes=0,dwords=0,external_copies=0;
    /* Construct and validate the entire wire sequence before any upload,
     * download or native submit. Packet bytes are reused for execution. */
    for(UINT i=0;i<count;i++)for(unsigned j=0;j<lists[i]->ordered_count;j++){
        List *l=lists[i];unsigned op=l->ordered[j];
        if(rows>=capacity)fatal("invalid timestamp segment count");
        uint8_t *p=packet+rows++*56;
        if(op>=ORDER_TIMESTAMP_FIRST){
            unsigned index=op-ORDER_TIMESTAMP_FIRST;
            if(index>=l->timestamp_count)fatal("invalid timestamp segment index");
            TimestampOp *c=&l->timestamps[index];
            encode_ordered_write(p,c);
            if(c->dst&&c->dst->backing&&ordered_write_bytes(c)>scratch_size)scratch_size=(size_t)ordered_write_bytes(c);
        }else if(op==ORDER_GLOBAL_BARRIER)wh_put64(p,WIRE_GLOBAL_BARRIER);
        else if(op>=128&&op<192&&op-128<l->image_count&&enhanced_metadata(&l->images[op-128]))
            wh_put64(p,WIRE_GLOBAL_BARRIER);
        else if(op<64&&op<l->count){
            Copy *c=&l->copies[op];
            wh_put64(p,16);wh_put64(p+8,c->src->id);wh_put64(p+16,c->so);
            wh_put64(p+24,c->dst->id);wh_put64(p+32,c->doff);wh_put64(p+40,c->n);
            if((c->src->backing||c->dst->backing)&&c->n>scratch_size)scratch_size=(size_t)c->n;
        }else fatal("unsupported timestamp segment operation");
    }
    if(rows!=capacity||(rows&&wh_rpc_call(&d->rpc,86,packet,rows*56,NULL,0)))
        fatal("native timestamp whole-sequence preflight failed");
    if((!scratch_size&&!has_wait)||scratch_size>16u*1024u*1024u)fatal("invalid timestamp transfer scratch capacity");
    uint8_t local[4096];
    uint8_t *scratch=scratch_size<=sizeof(local)?local:malloc(scratch_size);
    if(!scratch)fatal("timestamp transfer scratch allocation");
    /* Wait before first CPU upload, even if the first segment is empty.
     * Each synchronous segment subsequently retires before publication. */
    if(queue->ticket){
        uint8_t ticket[8];wh_put64(ticket,queue->ticket);
        if(wh_rpc_call(&d->rpc,33,ticket,8,NULL,0))fatal("timestamp dependency queue wait failed");
    }
    size_t first=0,index=0,pending=0;
    for(UINT i=0;i<count;i++)for(unsigned j=0;j<=lists[i]->ordered_count;j++,index++){
        List *l=lists[i];
        if(l->wait64_resource&&j==l->wait64_position){
            flush_timestamp_rows(d,packet+first*56,&pending);first=index;
            wait64_consume(l);
        }
        if(j==l->ordered_count)break;
        unsigned op=l->ordered[j];
        if(op>=ORDER_TIMESTAMP_FIRST){
            TimestampOp *c=&l->timestamps[op-ORDER_TIMESTAMP_FIRST];
            pending++;
            if(c->dst&&c->dst->backing){
                flush_timestamp_rows(d,packet+first*56,&pending);first=index+1;
                if(FAILED(download_virtual_into(c->dst,c->offset,ordered_write_bytes(c),scratch,scratch_size)))
                    fatal("dependent timestamp writeback failed");
                if(c->heap)writes+=c->count;else dwords++;
            }
        }else if(op<64){
            Copy *c=&l->copies[op];
            int external=c->src->backing||c->dst->backing;
            if(external){
                flush_timestamp_rows(d,packet+first*56,&pending);first=index;
                if(c->src->backing&&FAILED(upload_virtual_into(c->src,c->so,c->n,scratch,scratch_size)))
                    fatal("dependent timestamp source upload failed");
            }
            pending++;
            if(external){
                flush_timestamp_rows(d,packet+first*56,&pending);first=index+1;
                if(c->dst->backing&&FAILED(download_virtual_into(c->dst,c->doff,c->n,scratch,scratch_size)))
                    fatal("dependent timestamp copy writeback failed");
                if(!backing_live(c->src)||!backing_live(c->dst))fatal("dependent timestamp backing retired");
                external_copies++;
            }
        }else pending++;
    }
    flush_timestamp_rows(d,packet+first*56,&pending);free(packet);
    if(scratch!=local)free(scratch);
    queue->ticket=0;
    printf("V07 EXTERNAL_TIMESTAMP_DEPENDENCIES PASS queries=%u copies=%u\n",writes,external_copies);
    if(dwords)printf("V07 EXTERNAL_DWORD_DEPENDENCIES PASS writes=%u\n",dwords);
}
/* Send immutable PSO state, actual strides, root initialization mask and
   the complete recorded draw. No native address or executable module is
   supplied by the guest. The host decides whether execution is qualified. */
static HRESULT submit_raw_graphics(ImageOp *op,uint64_t resource,uint64_t sampler,UINT *executed){
    Pipeline *p=op->pipeline;InputSnapshot *s=op->input;
    uint8_t draw[WH_INPUT_DRAW_MAX],spec[264]={0},reply[4]={0};
    size_t draw_bytes=wh_ia_draw_observation(&s->draw,draw,sizeof(draw));
    if(!draw_bytes||!p->raw_profile||p->raw_profile_bytes<144||p->raw_profile_bytes>3480)return E_INVALIDARG;
    wh_put32(spec,s->topology);wh_put32(spec+4,s->draw.view_count);
    for(UINT i=0;i<s->draw.view_count;i++){
        UINT slot=s->draw.views[i].slot;
        wh_put32(spec+8+8*i,slot);wh_put32(spec+12+8*i,s->bindings.vertices[slot].stride);
    }
    size_t spec_bytes=8+8*s->draw.view_count;
    size_t profile_bytes=p->raw_profile_bytes+12+p->root->len+p->raw_vs_bytes+p->raw_ps_bytes;
    size_t profile_at=360+8*s->extra_count,total=profile_at+profile_bytes+spec_bytes+draw_bytes;
    uint8_t *wire=calloc(1,total);if(!wire)return E_OUTOFMEMORY;
    memcpy(wire,"WHGDR1\0\0",8);wh_put32(wire+8,(UINT)profile_bytes);wh_put32(wire+12,(UINT)spec_bytes);
    wh_put32(wire+16,(UINT)draw_bytes);wh_put32(wire+20,s->extra_count);
    wh_put64(wire+24,resource);wh_put64(wire+32,sampler);wh_put64(wire+40,op->graphics.initialized);
    if(s->depth){wh_put64(wire+48,s->depth->id);wh_put32(wire+56,s->stencil_ref);}
    FLOAT viewport[6]={s->viewport.TopLeftX,s->viewport.TopLeftY,s->viewport.Width,s->viewport.Height,s->viewport.MinDepth,s->viewport.MaxDepth};
    for(UINT i=0;i<6;i++){uint32_t bits;memcpy(&bits,&viewport[i],4);wh_put32(wire+64+4*i,bits);}
    LONG scissor[4]={s->scissor.left,s->scissor.top,s->scissor.right,s->scissor.bottom};
    for(UINT i=0;i<4;i++)wh_put32(wire+88+4*i,(UINT)scissor[i]);
    for(UINT i=0;i<64;i++)wh_put32(wire+104+4*i,op->graphics.values[i]);
    for(UINT i=0;i<s->extra_count;i++)wh_put64(wire+360+8*i,s->extra[i]->id);
    uint8_t *at=wire+profile_at;
    memcpy(at,p->raw_profile,p->raw_profile_bytes);at+=p->raw_profile_bytes;
    wh_put32(at,(UINT)p->root->len);wh_put32(at+4,(UINT)p->raw_vs_bytes);wh_put32(at+8,(UINT)p->raw_ps_bytes);at+=12;
    memcpy(at,p->root->bytes,p->root->len);at+=p->root->len;
    memcpy(at,p->raw_pair,p->raw_vs_bytes+p->raw_ps_bytes);at+=p->raw_vs_bytes+p->raw_ps_bytes;
    memcpy(at,spec,spec_bytes);memcpy(at+spec_bytes,draw,draw_bytes);
    HRESULT hr=status(wh_rpc_call(&s->device->rpc,123,wire,total,reply,sizeof(reply)));free(wire);
    if(SUCCEEDED(hr)){*executed=wh_get32(reply);if(*executed>1)return E_FAIL;}
    return hr;
}
/* Called only at the ordered input boundary after prior work has
   retired. Retain the recorded heaps, not the list's current bindings. */
static void execute_raw_graphics_observation(ImageOp *op){
    Pipeline *p=op->pipeline;InputSnapshot *s=op->input;Device *d=s->device;
    WhGuestGraphicsCapture resources={0},samplers={0};
    HRESULT resource_hr=wh_guest_graphics_capture_impl(d,p->root,s->table_heaps[0],
        s->table_handles[0],p->raw_pair,p->raw_vs_bytes,p->raw_pair+p->raw_vs_bytes,p->raw_ps_bytes,
        &resources,s->table_handles,1);
    HRESULT sampler_hr=wh_guest_graphics_sampler_capture(d,s->table_heaps[1],&samplers);
    int resource_ok=SUCCEEDED(resource_hr),sampler_ok=SUCCEEDED(sampler_hr);
    UINT executed=0;HRESULT prepare_hr=E_NOTIMPL;
    if(getenv("WORMHOLE_NATIVE_RAW_GRAPHICS_LIBRARY")||getenv("WORMHOLE_NATIVE_RAW_GRAPHICS_JIT_SCRIPT"))
        prepare_hr=submit_raw_graphics(op,resource_ok?resources.table:0,sampler_ok?samplers.table:0,&executed);
    if(resource_ok&&FAILED(wh_guest_graphics_retire(&resources)))fatal("raw resource observation retirement failed");
    if(sampler_ok&&FAILED(wh_guest_graphics_retire(&samplers)))fatal("raw sampler observation retirement failed");
    fprintf(stderr,"V07 LIVE_RAW_DRAW_RESULT hr=%08lx executed=%u\n",(unsigned long)(uint32_t)prepare_hr,executed);
    if(SUCCEEDED(prepare_hr)&&executed==1){
        const char *enabled=getenv("WORMHOLE_NATIVE_RAW_GRAPHICS_EXECUTION");
        if(!enabled||strcmp(enabled,"1"))fatal("unexpected raw execution");
        return;
    }
    fprintf(stderr,"V07 RAW_OBSERVATION_DRAW resources=%u resource_hr=%08lx samplers=%u sampler_hr=%08lx initialized=%u executed=0\n",
        (unsigned)resource_ok,(unsigned long)(uint32_t)resource_hr,
        (unsigned)sampler_ok,(unsigned long)(uint32_t)sampler_hr,
        (unsigned)__builtin_popcountll(op->graphics.initialized));
    fatal("raw graphics observation stopped before unqualified draw");
}
static void execute_ordered_impl(Queue *queue,UINT count,List *const *lists){
    Device *d=queue->obj.parent;
    Resource *resources[256];D3D12_RESOURCE_STATES states[256];
    size_t used=validate_images(count,lists,resources,states);
    size_t total_dispatch=0,total_copy=0,total_image=0,inline_count=0,typed_count=0,total_barriers=0,total_timestamps=0,input_count=0,indirect_count=0,sparse_copy_count=0;
    int timestamp_backing=0,dword_backing=0,virtual_dword_backing=0,external_copy=0,segment_image_unsupported=0;
    unsigned enhanced_count=0;
    size_t resolved_queries=0;unsigned wait_count=0;
    for(UINT i=0;i<count;i++){
        List *l=lists[i];total_dispatch+=l->dispatch_count;total_copy+=l->count;total_image+=l->image_count;
        total_barriers+=l->barrier_count;total_timestamps+=l->timestamp_count;
        segment_image_unsupported|=!segment_metadata_only(l);
        for(unsigned j=0;j<l->image_count;j++){
            if(enhanced_metadata(&l->images[j]))enhanced_count++;
            if(l->images[j].input||l->images[j].words[0]==WH_DEPTH_CLEAR_OP)input_count++;
            if(l->images[j].words[0]==WH_SPARSE_TEXTURE_COPY_OP||l->images[j].words[0]==WH_SPARSE_IMAGE_COPY_OP)sparse_copy_count++;
        }
        if(l->wait64_resource){if(!wait64_live(l))fatal("invalid slot 74 lease");wait_count++;}
        if(l->ordered_count!=l->dispatch_count+l->count+l->image_count+l->barrier_count+l->timestamp_count||total_dispatch>64||total_copy>4096)fatal("invalid ordered submission size");
        for(unsigned j=0;j<l->timestamp_count;j++){
            TimestampOp *op=&l->timestamps[j];
            if(op->dst&&!(op->heap?timestamp_destination(l,op->dst,op->offset,op->count,op->direct_address):dword_destination(l,op->dst,op->offset)))fatal("ordered write destination changed");
            if(op->dst){
                if(op->count>65536-resolved_queries)fatal("timestamp resolve exceeds native limit");
                resolved_queries+=op->count;
                if(op->dst->backing){timestamp_backing=1;if(!op->heap)dword_backing=1;if(op->dst->virtual_dword.module)virtual_dword_backing=1;}
            }
        }
        for(unsigned j=0;j<l->dispatch_count;j++){
            ComputeDispatch *c=&l->dispatches[j];if(c->uav&&c->uav->mapped)fatal("mapped compute UAV");
            if(c->typed){typed_count++;if(c->typed->indirect_args)indirect_count++;continue;}
            if(c->pipeline->root->inline_abi){inline_count++;for(unsigned k=0;k<32;k++)if(c->args.views[k]&&c->args.views[k]->mapped)fatal("mapped inline resource");if(c->args.table_backing&&c->args.table_backing->mapped)fatal("mapped table backing");}
        }
        for(unsigned j=0;j<l->count;j++)if(l->copies[j].src->backing||l->copies[j].dst->backing)external_copy=1;
    }
    if(input_count&&(wait_count||external_copy||timestamp_backing))fatal("external backing or leased wait mixed with input draw unsupported");
    /* A transfer-only external DWORD stream publishes each write after
     * its segment retires, including repeated writes to the same address. */
    if(virtual_dword_backing&&(total_dispatch||segment_image_unsupported))fatal("mixed virtual DWORD graphics/compute unsupported");
    if(wait_count){
        if(total_dispatch||segment_image_unsupported||external_copy)fatal("slot 74 mixed graphics/compute or external copy unsupported");
        preflight_timestamp_backings(count,lists);
        preflight_timestamp_copies(count,lists);
        execute_timestamp_copy_segments(queue,count,lists,total_copy+total_timestamps+total_barriers+total_image,1);
        for(size_t k=0;k<used;k++)resources[k]->state=states[k];
        if(enhanced_count)printf("V07 BARRIER146_COMPLETED count=%u segmented=1\n",enhanced_count);
        return;
    }
    if(external_copy||(dword_backing&&!total_dispatch&&!segment_image_unsupported)){
        if(!timestamp_backing||total_dispatch||segment_image_unsupported||(external_copy&&total_image)||!d->xmem_writeback)
            fatal("XMem mixed copy unsupported");
        preflight_timestamp_backings(count,lists);
        preflight_timestamp_copies(count,lists);
        execute_timestamp_copy_segments(queue,count,lists,total_copy+total_timestamps+total_barriers+total_image,0);
        for(size_t k=0;k<used;k++)resources[k]->state=states[k];
        if(enhanced_count)printf("V07 BARRIER146_COMPLETED count=%u segmented=1\n",enhanced_count);
        return;
    }
    // Native-only copy/compute may share the ordered packet with external
    // timestamp resolves: their operands cannot observe or overwrite the
    // separate external mirrors. Keep all commands in one host-preflighted
    // synchronous submission. External consumers and images are not yet
    // admitted; they require point-of-use synchronization instead.
    if(timestamp_backing){
        if(total_image||typed_count)fatal("external timestamp image submission unsupported");
        for(UINT i=0;i<count;i++){
            List *l=lists[i];
            for(unsigned j=0;j<l->count;j++){
                Copy *c=&l->copies[j];
                if(!timestamp_native_operand(c->src)||!timestamp_native_operand(c->dst))
                    fatal("external timestamp copy operand unsupported");
            }
            for(unsigned j=0;j<l->dispatch_count;j++){
                ComputeDispatch *c=&l->dispatches[j];
                if(!timestamp_native_operand(c->uav)||!timestamp_native_operand(c->args.table_backing))
                    fatal("external timestamp compute operand unsupported");
                for(unsigned k=0;k<32;k++)
                    if(!timestamp_native_operand(c->args.views[k]))
                        fatal("external timestamp descriptor operand unsupported");
            }
        }
        preflight_timestamp_backings(count,lists);
    }
    // External memory cannot be treated as a coherent native alias. In the
    // initial copy-only/draw profile, synchronize exactly at each use.
    int external=0;size_t multi_rows=0;
    int async_native_only=1,async_images_ok=1,async_work=(total_copy||total_dispatch);
    for(UINT i=0;i<count;i++){
        List *l=lists[i];
        for(unsigned j=0;j<l->count;j++){
            Copy *c=&l->copies[j];
            if(!timestamp_native_operand(c->src)||!timestamp_native_operand(c->dst))async_native_only=0;
        }
        for(unsigned j=0;j<l->dispatch_count;j++){
            ComputeDispatch *c=&l->dispatches[j];
            if(!timestamp_native_operand(c->uav))async_native_only=0;
            if(c->typed)for(unsigned k=0;k<32;k++)
                if(!timestamp_native_operand(c->typed->images[k]))async_native_only=0;
        }
    }
    for(UINT i=0;i<count;i++)for(unsigned j=0;j<lists[i]->image_count;j++){
        ImageOp *op=&lists[i]->images[j];
        if(op->words[0])async_work=1;
        if(!wh_async_image_op(op->words[0]))async_images_ok=0;
        if(!timestamp_native_operand(op->image)||!timestamp_native_operand(op->buffer))async_native_only=0;
        if(op->image->xg_addressed||(op->buffer&&(op->buffer->xg_addressed||op->buffer->retail_addressed)))external=1;
        if(op->words[0]==12){
            multi_rows+=(size_t)op->words[5];
            for(unsigned slot=0;slot<32;slot++){
                Resource *r=op->graphics.views[slot];
                if(r&&(r->retail_addressed||r->xg_addressed))external=1;
            }
        }
    }
    if(input_count&&(external||!async_native_only))fatal("external image or compute operand mixed with input draw unsupported");
    if(external){
        if(total_dispatch||total_copy||total_timestamps||enhanced_count||sparse_copy_count)fatal("external texture/root mixed submission unsupported");
        if(queue->ticket){uint8_t ticket[8];wh_put64(ticket,queue->ticket);if(wh_rpc_call(&d->rpc,33,ticket,8,NULL,0))fatal("external texture queue wait failed");}
        for(UINT i=0;i<count;i++)for(unsigned j=0;j<lists[i]->ordered_count;j++){
            unsigned index=lists[i]->ordered[j];
            if(index==ORDER_GLOBAL_BARRIER){
                uint8_t barrier[56]={0};wh_put64(barrier,WIRE_GLOBAL_BARRIER);
                if(wh_rpc_call(&d->rpc,40,barrier,sizeof(barrier),NULL,0))fatal("external cache barrier failed");
                continue;
            }
            if(index<128||index>=192)fatal("external image operation order");
            ImageOp *op=&lists[i]->images[index-128];unsigned kind=(unsigned)op->words[0];if(!kind)continue;
            if(retail_microtile_execution_desc(&op->image->desc)&&kind!=2&&kind!=4&&kind!=5)fatal("unsupported microtile operation");
            if(op->image->xg_addressed&&kind!=2&&kind!=4&&kind!=5&&kind!=8&&kind!=9&&kind!=10&&kind!=13&&kind!=14&&kind!=15)fatal("unsupported XG image use");
            if(op->buffer&&op->buffer->xg_addressed&&kind!=5&&kind!=10&&kind!=15)fatal("unsupported XG source use");
            if((kind==5||kind==10||kind==15)&&op->image->xg_addressed&&op->buffer->xg_addressed&&
                op->image->guest_va<op->buffer->guest_va+op->buffer->xg_bytes&&op->buffer->guest_va<op->image->guest_va+op->image->xg_bytes)fatal("overlapping XG texture copy");
            if(op->buffer&&op->buffer->retail_addressed){
                if(kind!=6)fatal("unsupported addressed image transfer buffer");
                uint64_t offset=op->words[4];if(FAILED(upload_virtual(op->buffer,offset,op->buffer->desc.Width-offset)))fatal("retail root SRV upload failed");
            }
            if(kind==13&&op->image->xg_addressed&&FAILED(sync_xg_mip(op->image,(UINT)op->words[5],0)))fatal("XG mip source upload failed");
            if(kind==15&&op->buffer->xg_addressed&&FAILED(sync_xg_mip(op->buffer,(UINT)op->words[4],0)))fatal("XG mip copy source upload failed");
            if((kind==2||kind==8||kind==9||kind==10)&&op->image->xg_addressed&&FAILED(sync_xg_texture(op->image,0)))fatal("XG source upload failed");
            if((kind==5||kind==10)&&op->buffer->xg_addressed&&FAILED(sync_xg_texture(op->buffer,0)))fatal("XG copy source upload failed");
            if(kind==12){
                unsigned kinds[32];unsigned params=wh_retail_raster_roots(op->pipeline->root,kinds,NULL);
                uint8_t wire[33*48];unsigned rows=0;
                for(unsigned slot=0;slot<params;slot++){
                    Resource *r=op->graphics.views[slot];if(!r)continue;
                    uint64_t offset=op->graphics.offsets[slot],bytes=r->desc.Width-offset;
                    if(kinds[slot]==2&&bytes>65536)bytes=65536;
                    if(r->retail_addressed&&FAILED(upload_virtual(r,offset,bytes)))fatal("multi-root backing upload failed");
                    uint64_t binding[6]={11,op->image->id,op->pipeline->id,slot,r->id,offset};
                    for(unsigned k=0;k<6;k++)wh_put64(wire+48*rows+8*k,binding[k]);
                    rows++;
                }
                if(rows!=op->words[5])fatal("multi-root wire count mismatch");
                for(unsigned k=0;k<6;k++)wh_put64(wire+48*rows+8*k,op->words[k]);
                if(wh_rpc_call(&d->rpc,21,wire,48*(rows+1),NULL,0))fatal("native multi-root draw failed");
            }else{
                uint8_t wire[48];for(unsigned k=0;k<6;k++)wh_put64(wire+8*k,op->words[k]);
                if(wh_rpc_call(&d->rpc,21,wire,sizeof(wire),NULL,0))fatal("native external image batch failed");
            }
            if((kind==14||kind==15)&&op->image->xg_addressed&&FAILED(sync_xg_mip(op->image,(UINT)op->words[kind==14?5:3],1)))fatal("XG mip destination writeback failed");
            if((kind==4||kind==5||kind==9||kind==10)&&op->image->xg_addressed&&FAILED(sync_xg_texture(op->image,1)))fatal("XG destination writeback failed");
        }
        for(size_t k=0;k<used;k++)resources[k]->state=states[k];queue->ticket=0;return;
    }
    // Mixed operations travel as one ordered wire packet. The host
    // validates all records and submits one native command buffer.
    unsigned kinds=(total_dispatch!=0)+(total_copy!=0)+(total_image!=0);
    int asynchronous=d->async_compute&&queue->type==D3D12_COMMAND_LIST_TYPE_COMPUTE&&total_dispatch&&!total_image&&!inline_count&&!typed_count&&!total_barriers&&!total_timestamps;
    if(wh_async_ordered_allowed(d->async_ordered,async_work,async_native_only,async_images_ok,
        inline_count!=0,total_barriers!=0,total_timestamps!=0,enhanced_count!=0))asynchronous=1;
    if(input_count||indirect_count||sparse_copy_count)asynchronous=0;
    if(kinds>1||inline_count||typed_count||asynchronous||total_barriers||total_timestamps||enhanced_count||multi_rows||input_count||sparse_copy_count){
        size_t capacity=total_dispatch+total_copy+total_image+32*inline_count+total_barriers+total_timestamps+multi_rows;
        if(capacity>6464)fatal("ordered packet exceeds native limit");
        // Call-local storage: no queue-shared scratch or new lock ordering.
        // Every transmitted record, including unused wire words, is zeroed.
        uint8_t local[4096];
        size_t bytes=capacity*56;
        uint8_t *packet=bytes<=sizeof(local)?local:malloc(bytes);
        if(!packet)fatal("ordered packet allocation");
        memset(packet,0,bytes);
        size_t n=0;unsigned previous=0,groups=0;
        for(UINT i=0;i<count;i++)for(unsigned j=0;j<lists[i]->ordered_count;j++){
            List *l=lists[i];unsigned op=l->ordered[j];
            if(op>=128&&op<192&&l->images[op-128].words[0]==WH_SPARSE_IMAGE_COPY_OP){
                if(n&&wh_rpc_call(&d->rpc,40,packet,n*56,NULL,0))fatal("pre-sparse image copy segment failed");
                n=0;memset(packet,0,bytes);previous=0;groups++;
                ImageOp *copy=&l->images[op-128];uint8_t wire[56]={0};
                wh_put32(wire,1);wh_put32(wire+4,12);wh_put64(wire+8,copy->image->id);
                wh_put64(wire+16,copy->buffer->id);wh_put64(wire+24,copy->words[3]);
                for(unsigned k=0;k<4;k++)wh_put32(wire+32+4*k,(UINT)(copy->words[4]>>(16*k))&65535u);
                for(unsigned k=0;k<2;k++)wh_put32(wire+48+4*k,(UINT)(copy->words[5]>>(16*k))&65535u);
                if(wh_rpc_call(&d->rpc,129,wire,sizeof(wire),NULL,0))fatal("native sparse image copy failed");
                continue;
            }
            if(op>=128&&op<192&&l->images[op-128].words[0]==WH_SPARSE_TEXTURE_COPY_OP){
                if(n&&wh_rpc_call(&d->rpc,40,packet,n*56,NULL,0))fatal("pre-sparse texture segment failed");
                n=0;memset(packet,0,bytes);previous=0;groups++;
                ImageOp *copy=&l->images[op-128];uint8_t wire[60]={0};
                wh_put32(wire,1);wh_put32(wire+4,11);wh_put64(wire+8,copy->image->id);
                wh_put64(wire+16,copy->buffer->id);wh_put64(wire+24,copy->words[3]);
                wh_put32(wire+32,(UINT)copy->words[4]);wh_put32(wire+36,(UINT)(copy->words[4]>>32)&0x7fffffffu);
                wh_put32(wire+40,(UINT)(copy->words[4]>>63));
                for(unsigned k=0;k<4;k++)wh_put32(wire+44+4*k,(UINT)(copy->words[5]>>(16*k))&65535u);
                if(wh_rpc_call(&d->rpc,129,wire,sizeof(wire),NULL,0))fatal("native reserved texture transfer failed");
                continue;
            }
            if(op>=128&&op<192&&(l->images[op-128].input||l->images[op-128].words[0]==WH_DEPTH_CLEAR_OP)){
                /* The normalized input RPC checks the actual index bytes
                 * after preceding GPU operations have completed. Flush at
                 * this boundary; do not reorder or fabricate completion. */
                if(n&&wh_rpc_call(&d->rpc,40,packet,n*56,NULL,0))fatal("pre-input ordered segment failed");
                n=0;memset(packet,0,bytes);previous=0;groups++;
                ImageOp *image_op=&l->images[op-128];InputSnapshot *input=image_op->input;
                if(image_op->words[0]==WH_DEPTH_CLEAR_OP){
                    uint8_t clear_wire[16];wh_put64(clear_wire,image_op->image->id);wh_put32(clear_wire+8,(UINT)image_op->words[2]);wh_put32(clear_wire+12,(UINT)image_op->words[3]);
                    if(wh_rpc_call(&d->rpc,105,clear_wire,16,NULL,0))fatal("native depth clear failed");
                }else{
                    if(image_op->pipeline&&image_op->pipeline->raw_pair){
                        execute_raw_graphics_observation(image_op);
                        continue;
                    }
                    uint8_t draw_wire[40+116+5120+WH_INPUT_DRAW_MAX]={0};size_t prefix=60+8*input->extra_count+40*input->table_count;
                    if(input->depth){wh_put64(draw_wire,input->depth->id);wh_put32(draw_wire+8,input->stencil_ref);}
                    wh_put32(draw_wire+12,input->extra_count);
                    FLOAT viewport[6]={input->viewport.TopLeftX,input->viewport.TopLeftY,input->viewport.Width,input->viewport.Height,input->viewport.MinDepth,input->viewport.MaxDepth};
                    for(UINT i=0;i<6;i++){uint32_t bits;memcpy(&bits,&viewport[i],4);wh_put32(draw_wire+16+4*i,bits);}
                    LONG scissor[4]={input->scissor.left,input->scissor.top,input->scissor.right,input->scissor.bottom};
                    for(UINT i=0;i<4;i++)wh_put32(draw_wire+40+4*i,(UINT)scissor[i]);
                    wh_put32(draw_wire+56,input->table_count);
                    for(UINT i=0;i<input->extra_count;i++)wh_put64(draw_wire+60+8*i,input->extra[i]->id);
                    for(UINT i=0;i<input->table_count;i++){
                        const GraphicsTableRow *t=&input->table[i];uint8_t *at=draw_wire+60+8*input->extra_count+40*i;
                        wh_put64(at,t->parameter);wh_put64(at+8,t->descriptor);wh_put64(at+16,(t->kind==3||t->kind==6)?t->sampler:t->resource->id);wh_put64(at+24,t->offset);wh_put64(at+32,t->bytes);
                    }
                    size_t draw_bytes=wh_ia_draw_profile(&input->draw,draw_wire+prefix,sizeof(draw_wire)-prefix,1);
                    if(!draw_bytes)fatal("native input snapshot encoding failed");
                    if(input->indirect_args){
                        const size_t total=draw_bytes+prefix;
                        if(total>sizeof(draw_wire)-40)fatal("indirect graphics packet extent");
                        memmove(draw_wire+40,draw_wire,total);
                        wh_put64(draw_wire,input->indirect_args->id);wh_put64(draw_wire+8,input->argument_offset);
                        wh_put64(draw_wire+16,input->indirect_count?input->indirect_count->id:0);
                        wh_put64(draw_wire+24,input->count_offset);wh_put32(draw_wire+32,input->max_count);wh_put32(draw_wire+36,input->stride);
                        if(wh_rpc_call(&d->rpc,128,draw_wire,total+40,NULL,0))fatal("native indirect graphics failed");
                    }else if(wh_rpc_call(&d->rpc,110,draw_wire,draw_bytes+prefix,NULL,0))fatal("native input draw failed");
                }
                continue;
            }
            if(op>=64&&op<128){
                TypedDispatch *t=l->dispatches[op-64].typed;
                if(t&&t->indirect_args){
                    /* Actual argument bytes may be written by prior GPU
                     * commands, so retire the preceding ordered segment. */
                    if(n&&wh_rpc_call(&d->rpc,40,packet,n*56,NULL,0))fatal("pre-indirect ordered segment failed");
                    n=0;memset(packet,0,bytes);previous=0;groups++;
                    uint8_t wire[48]={0};
                    wh_put64(wire,t->id);wh_put64(wire+8,t->indirect_args->id);wh_put64(wire+16,t->argument_offset);
                    wh_put64(wire+24,t->indirect_count?t->indirect_count->id:0);wh_put64(wire+32,t->count_offset);
                    wh_put32(wire+40,t->max_count);wh_put32(wire+44,t->stride);
                    if(wh_rpc_call(&d->rpc,127,wire,sizeof(wire),NULL,0))fatal("native indirect compute failed");
                    continue;
                }
            }
            unsigned kind;
            if(op>=ORDER_TIMESTAMP_FIRST){
                unsigned index=op-ORDER_TIMESTAMP_FIRST;
                if(index>=l->timestamp_count)fatal("invalid timestamp order");
                kind=ordered_write_kind(&l->timestamps[index]);
            }else kind=op==ORDER_GLOBAL_BARRIER?WIRE_GLOBAL_BARRIER:op>=128?21:op>=64?38:16;
            if(kind==21&&!l->images[op-128].words[0]){
                if(enhanced_metadata(&l->images[op-128]))kind=WIRE_GLOBAL_BARRIER;
                else continue;
            }
            if(kind==38&&l->dispatches[op-64].typed)kind=79;
            else if(kind==38&&l->dispatches[op-64].pipeline->root->inline_abi)kind=42;
            if(kind!=previous){groups++;previous=kind;}
            uint8_t *p=packet+n*56;wh_put64(p,kind);p+=8;
            if(kind==WIRE_GLOBAL_BARRIER){n++;continue;}
            if(kind==WIRE_TIMESTAMP_WRITE||kind==WIRE_TIMESTAMP_RESOLVE||kind==WIRE_DWORD_WRITE){
                encode_ordered_write(p-8,&l->timestamps[op-ORDER_TIMESTAMP_FIRST]);
            }else if(kind==79){
                TypedDispatch *t=l->dispatches[op-64].typed;
                wh_put64(p,t->id);for(unsigned k=0;k<3;k++)wh_put64(p+8+8*k,t->groups[k]);
            }else if(kind==42){
                ComputeDispatch *c=&l->dispatches[op-64];wh_put64(p,c->pipeline->id);
                for(unsigned k=0;k<32;k++){
                    uint8_t *arg=packet+(++n)*56;wh_put64(arg,43);
                    if(c->args.views[k]){wh_put64(arg+8,c->args.views[k]->id);wh_put64(arg+16,c->args.offsets[k]);}
                    wh_put64(arg+24,c->args.values[k]);
                }
            }else if(kind==38){
                ComputeDispatch *c=&l->dispatches[op-64];wh_put64(p,c->pipeline->id);wh_put64(p+8,c->uav->id);wh_put64(p+16,c->offset);
            }else if(kind==21){
                ImageOp *c=&l->images[op-128];
                if(c->words[0]==12){
                    unsigned rows=0;
                    for(unsigned slot=0;slot<32;slot++){
                        Resource *r=c->graphics.views[slot];if(!r)continue;
                        uint64_t binding[6]={11,c->image->id,c->pipeline->id,slot,r->id,c->graphics.offsets[slot]};
                        for(unsigned v=0;v<6;v++)wh_put64(p+8*v,binding[v]);
                        rows++;p=packet+(++n)*56;wh_put64(p,21);p+=8;
                    }
                    if(rows!=c->words[5])fatal("ordered multi-root binding count mismatch");
                }
                for(unsigned v=0;v<6;v++)wh_put64(p+8*v,c->words[v]);
            }else{
                Copy *c=&l->copies[op];wh_put64(p,c->src->id);wh_put64(p+8,c->so);wh_put64(p+16,c->dst->id);wh_put64(p+24,c->doff);wh_put64(p+32,c->n);
            }
            n++;
        }
        uint8_t reply[8];
        int32_t rc=n?wh_rpc_call(&d->rpc,asynchronous?59:40,packet,n*56,asynchronous?reply:NULL,asynchronous?sizeof(reply):0):0;
        if(packet!=local)free(packet);
        if(rc)fatal("native unified batch failed");
        if(typed_count){
            if(asynchronous)printf("CORE RETAIL_TYPED_DISPATCH_ISSUED count=%llu ticket=%llu\n",(unsigned long long)typed_count,(unsigned long long)wh_get64(reply));
            else printf("V07 RETAIL_TYPED_DISPATCH_COMPLETED count=%llu\n",(unsigned long long)typed_count);
        }
        if(enhanced_count)printf("V07 BARRIER146_COMPLETED count=%u segmented=0\n",enhanced_count);
        if(timestamp_backing){
            unsigned written=0,dwords=0;
            for(UINT i=0;i<count;i++)for(unsigned j=0;j<lists[i]->timestamp_count;j++){
                TimestampOp *op=&lists[i]->timestamps[j];
                if(!op->dst||!op->dst->backing)continue;
                if(FAILED(download_virtual(op->dst,op->offset,ordered_write_bytes(op))))
                    fatal("external timestamp writeback failed");
                if(op->heap)written+=op->count;else dwords++;
            }
            printf("V07 EXTERNAL_TIMESTAMP_WRITEBACK PASS queries=%u\n",written);
            if(dwords)printf("V07 EXTERNAL_DWORD_WRITEBACK PASS writes=%u\n",dwords);
        }
        for(size_t k=0;k<used;k++)resources[k]->state=states[k];
        if(queue->type==D3D12_COMMAND_LIST_TYPE_COMPUTE)printf("V06 MIXED COMPUTE dispatches=%llu copies=%llu groups=%u\n",(unsigned long long)total_dispatch,(unsigned long long)total_copy,groups);
        if(queue->type==D3D12_COMMAND_LIST_TYPE_DIRECT)printf("V06 MIXED DIRECT dispatches=%llu copies=%llu image_ops=%llu groups=%u\n",(unsigned long long)total_dispatch,(unsigned long long)total_copy,(unsigned long long)total_image,groups);
        if(n||input_count||sparse_copy_count||indirect_count){
            queue->ticket=asynchronous?wh_get64(reply):0;
            if(input_count)printf("P1 GUEST_INPUT_DRAW_COMPLETED count=%llu segmented=1\n",(unsigned long long)input_count);
            if(asynchronous)printf("CORE GUEST_ORDERED_ASYNC ticket=%llu rows=%llu\n",(unsigned long long)queue->ticket,(unsigned long long)n);
        }
        return;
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
    if(groups)queue->ticket=0;
}
static void execute_ordered(Queue *queue,UINT count,List *const *lists){
    prepare_graphics_tables(count,lists);
    execute_ordered_impl(queue,count,lists);
    retire_graphics_tables(count,lists);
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
        if(!wh_allocator_native_storage(&l->allocator->command_memory,l->write_cursor,l->packet_end))
            fatal("guest command packet storage unsupported");
        for(unsigned j=0;j<l->count;j++){
            Copy *c=&l->copies[j];
            if(c->src->mapped||c->dst->mapped||!resource_resident(c->src)||!resource_resident(c->dst))fatal("mapped or nonresident resource in queue submission");
            if(!sparse_range(c->src,c->so,c->n)||!sparse_range(c->dst,c->doff,c->n))fatal("unmapped sparse range in queue submission");
        }
    }
    if(queue->type!=D3D12_COMMAND_LIST_TYPE_COPY){
        int addressed=0,only_copies=1;
        for(UINT i=0;i<count;i++){
            List *l=lists[i];
            if(l->ordered_count!=l->count||l->wait64_resource)only_copies=0;
            for(unsigned j=0;j<l->count;j++)
                if(l->copies[j].src->retail_addressed||l->copies[j].dst->retail_addressed)addressed=1;
        }
        if(!addressed||!only_copies){execute_ordered(queue,count,lists);return;}
    }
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
    init_obj(&f->obj,fence_vt,FENCE,d);
    *out=f;
    if (d->obj.vt==retail_device_vt && flags==D3D12_FENCE_FLAG_SHARED &&
        getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS"))
        fprintf(stderr,"WORMHOLE_NATIVE_RETAIL_SHARED_FENCE initial=%llu\n",
                (unsigned long long)initial);
    return S_OK;
}
static uint64_t WINAPI completed(Fence *f){
    uint64_t value=0;
    if(FAILED(wh_fence_completed(&f->backing,fence_poll_ticket,f->obj.parent,&value)))
        fatal("native fence poll failed");
    return value;
}
static HRESULT scheduler_drain(Device *d);
/* Xbox slot 12 returns an aligned CPU address. It is valid while this
 * fence wrapper is retained. The value is published only on real GPU
 * completion or CPU signal, including signals through shared aliases. */
static const volatile uint64_t *WINAPI completed_address(Fence *f){
    const volatile uint64_t *address=NULL;
    AcquireSRWLockExclusive(&scheduler_lock);
    HRESULT hr=wh_fence_get_address(&f->backing,fence_wait_ticket,f->obj.parent,&address);
    ReleaseSRWLockExclusive(&scheduler_lock);
    if(FAILED(hr)||!address)fatal("native fence completion address failed");
    if(getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS"))
        fprintf(stderr,"V07 FENCE_COMPLETION_ADDRESS PASS aligned=1\n");
    return address;
}
static HRESULT WINAPI signal_fence(Fence *f,uint64_t n){
    AcquireSRWLockExclusive(&scheduler_lock);
    HRESULT hr=wh_fence_signal_addressable(&f->backing,fence_poll_ticket,fence_wait_ticket,f->obj.parent,0,n);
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
    init_obj(&s->obj,l->obj.vt,LIST,l->obj.parent);
    addref(&s->allocator->obj);
    InterlockedIncrement(&s->allocator->deferred);
    for(unsigned i=0;i<2;i++)if(s->bound_heaps[i])addref(&s->bound_heaps[i]->obj);
    for(unsigned i=0;i<s->count;i++){addref(&s->copies[i].src->obj);addref(&s->copies[i].dst->obj);}
    for(unsigned i=0;i<s->image_count;i++){
        addref(&s->images[i].image->obj);
        if(s->images[i].buffer)addref(&s->images[i].buffer->obj);
        if(s->images[i].pipeline)addref(&s->images[i].pipeline->obj);
        retain_graphics_args(&s->images[i].graphics);
        input_snapshot_retain(s->images[i].input);
    }
    if(s->wait64_resource)addref(&s->wait64_resource->obj);
    if(s->timestamp_page)addref(&s->timestamp_page->obj);
    for(unsigned i=0;i<s->timestamp_count;i++){
        if(s->timestamps[i].heap)addref(&s->timestamps[i].heap->obj);
        if(s->timestamps[i].dst)addref(&s->timestamps[i].dst->obj);
    }
    if(s->root)addref(&s->root->obj);
    if(s->compute_root)addref(&s->compute_root->obj);
    if(s->pipeline)addref(&s->pipeline->obj);
    if(s->target)addref(&s->target->obj);
    if(s->depth_target)addref(&s->depth_target->obj);
    for(UINT i=0;i<s->extra_count;i++)addref(&s->extra_targets[i]->obj);
    retain_graphics_args(&s->graphics);input_state_retain(&s->input);
    if(s->uav)addref(&s->uav->obj);
    retain_args(&s->args);
    for(unsigned i=0;i<s->dispatch_count;i++){
        ComputeDispatch *c=&s->dispatches[i];
        addref(&c->pipeline->obj);
        if(c->uav)addref(&c->uav->obj);
        retain_args(&c->args);typed_retain(c->typed);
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
                hr=wh_fence_signal_addressable(&op->fence->backing,fence_poll_ticket,fence_wait_ticket,d,q->ticket,op->value);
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
        wh_fence_signal_addressable(&f->backing,fence_poll_ticket,fence_wait_ticket,d,q->ticket,n);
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
        int virtual_writes=0,dispatch_or_image=0;
        /* Validate the batch before retaining any snapshots. A cooperative
         * virtual lease pins allocation identity across a deferred wait.
         * This does not extend the physical mapping contract. */
        for(UINT i=0;i<count;i++){
            List *l=lists[i];
            if(!child(l?&l->obj:NULL,d,LIST)||l->phase!=CLOSED||FAILED(l->error)||
                l->generation!=l->allocator->generation||l->allocator->type!=q->type)
                fatal("invalid deferred command list");
            dispatch_or_image|=l->dispatch_count!=0||!segment_metadata_only(l);
            if(l->wait64_resource){if(!wait64_live(l))fatal("invalid deferred slot 74 lease");virtual_writes=1;}
            for(unsigned j=0;j<l->timestamp_count;j++){
                TimestampOp *t=&l->timestamps[j];
                if(t->dst&&t->dst->virtual_dword.module){
                    if(t->heap||!dword_destination(l,t->dst,t->offset))
                        fatal("invalid deferred virtual DWORD lease");
                    virtual_writes=1;
                }
            }
        }
        if(virtual_writes&&dispatch_or_image)fatal("deferred mixed virtual DWORD graphics/compute unsupported");
        for(UINT i=0;i<count;i++){
            List *l=lists[i];
            if(!child(l?&l->obj:NULL,d,LIST)||l->phase!=CLOSED||FAILED(l->error)||
                l->generation!=l->allocator->generation||l->allocator->type!=q->type)
                fatal("invalid deferred command list");
            if(!wh_allocator_native_storage(&l->allocator->command_memory,l->write_cursor,l->packet_end))
                fatal("guest command packet storage unsupported");
            /* Physical XMem mappings can be invalidated independently of
             * COM refs. Only the private virtual DWORD mirror owns a lease
             * that excludes allocator retirement throughout this wait. */
            for(unsigned j=0;j<l->timestamp_count;j++)
                if(l->timestamps[j].dst&&l->timestamps[j].dst->backing&&
                    !l->timestamps[j].dst->virtual_dword.module)
                    fatal("deferred external ordered write unsupported");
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
static HRESULT WINAPI retail_queue_query(RetailQueue *q,const GUID *iid,void **out){
    if (!out) return E_POINTER;
    *out=NULL;
    if (!iid) return E_POINTER;
    if (!supports(&q->core->obj,iid)) return E_NOINTERFACE;
    InterlockedIncrement(&q->refs);
    *out=q;
    return S_OK;
}
static ULONG WINAPI retail_queue_addref(RetailQueue *q){return (ULONG)InterlockedIncrement(&q->refs);}
static ULONG WINAPI retail_queue_release(RetailQueue *q){
    ULONG refs=(ULONG)InterlockedDecrement(&q->refs);
    if (!refs) {
        release(&q->core->obj);
        free(q);
    }
    return refs;
}
static HRESULT WINAPI retail_queue_device(RetailQueue *q,const GUID *iid,void **out){
    return get_device(&q->core->obj,iid,out);
}
static HRESULT WINAPI retail_create_queue(Device *d,const D3D12_COMMAND_QUEUE_DESC *desc,const GUID *iid,void **out){
    if (!out) return E_POINTER;
    *out=NULL;
    void *core=NULL;
    HRESULT hr=create_queue(d,desc,iid,&core);
    if (FAILED(hr)) return hr;
    RetailQueue *q=malloc(sizeof(*q));
    if (!q) {release(core);return E_OUTOFMEMORY;}
    q->vt=retail_queue_vt;
    q->core=core;
    q->refs=1;
    q->type=q->core->type;
    *out=q;
    return S_OK;
}
typedef struct {
    D3D12_COMMAND_LIST_TYPE type;
    UINT options, queue_index, engine_index;
} XboxComputeQueueDesc;
_Static_assert(sizeof(XboxComputeQueueDesc)==16,"Xbox compute queue description");

static HRESULT WINAPI retail_compute_queue(Device *d,const XboxComputeQueueDesc *desc,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12CommandQueue,out);
    if (FAILED(hr)) return hr;
    if (!desc) return E_INVALIDARG;
    if (desc->type!=D3D12_COMMAND_LIST_TYPE_COMPUTE || desc->options ||
        desc->queue_index>3 || desc->engine_index>1) return E_NOTIMPL;
    /* Guest queue and engine indices select logical queues. Each creation
     * has its own queue identity and fence state on the same Vulkan session. */
    D3D12_COMMAND_QUEUE_DESC native={.Type=D3D12_COMMAND_LIST_TYPE_COMPUTE};
    hr=retail_create_queue(d,&native,iid,out);
    if (SUCCEEDED(hr) && getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS"))
        fprintf(stderr,"WORMHOLE_NATIVE_COMPUTE_QUEUE queue=%u engine=%u\n",
                desc->queue_index,desc->engine_index);
    return hr;
}
static void WINAPI retail_execute(RetailQueue *q,UINT count,List *const *lists){
    execute(q->core,count,lists);
}
static void WINAPI retail_update_tiles(RetailQueue *q,Resource *r,UINT regions,
    const D3D12_TILED_RESOURCE_COORDINATE *coord,const D3D12_TILE_REGION_SIZE *size,
    MemoryHeap *h,UINT ranges,const D3D12_TILE_RANGE_FLAGS *range_flags,
    const UINT *offsets,const UINT *counts,D3D12_TILE_MAPPING_FLAGS flags){
    update_tiles(q->core,r,regions,coord,size,h,ranges,range_flags,offsets,counts,flags);
}
/* Observed slot 35 zero-flags candidate: regular command-list execution
 * associated with an already issued/pending frame origin. Extended
 * flags and larger batches are not inferred from the call convention. */
static void WINAPI retail_execute_frame(RetailQueue *q,UINT count,List *const *lists,uint64_t token,UINT flags){
    List *snapshot[64];SIZE_T got=0;
    if(flags||!count||count>64||!lists||
       !frame_submission_token(&q->core->obj.parent->frames,token)||
       !ReadProcessMemory(GetCurrentProcess(),lists,snapshot,count*sizeof(*snapshot),&got)||
       got!=count*sizeof(*snapshot)){
        fprintf(stderr,"V07 RETAIL_EXECUTE_FRAME_REJECT count=%u flags=%u\n",count,flags);
        fatal("unsupported extended retail queue submission");
    }
    execute(q->core,count,snapshot);
    if(getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS"))
        fprintf(stderr,"V07 RETAIL_EXECUTE_FRAME_ACCEPT count=%u token_present=%u\n",count,token!=0);
}
static HRESULT WINAPI retail_queue_signal(RetailQueue *q,Fence *f,uint64_t value){
    return queue_signal(q->core,f,value);
}
static HRESULT WINAPI retail_queue_wait(RetailQueue *q,Fence *f,uint64_t value){
    return queue_wait(q->core,f,value);
}
/* The guest queues share the native session's selected Vulkan queue family.
 * Query the native clock domain, not the CPU performance counter. */
static HRESULT WINAPI queue_timestamp_frequency(Queue *q,UINT64 *frequency){
    if(!frequency)return E_POINTER;
    uint8_t result[8];
    HRESULT hr=status(wh_rpc_call(&q->obj.parent->rpc,82,NULL,0,result,sizeof(result)));
    if(FAILED(hr))return hr;
    uint64_t value=wh_get64(result);
    if(!value)return E_FAIL;
    *frequency=value;
    return S_OK;
}
/* Xbox slot 19 returns GPU ticks and guest QPC ticks. The sample is
 * bracketed in the guest so Linux and Wine clock epochs need not agree. */
static HRESULT WINAPI queue_clock_calibration(Queue *q,UINT64 *gpu,UINT64 *cpu){
    if(!gpu||!cpu||gpu==cpu)return E_INVALIDARG;
    LARGE_INTEGER frequency;
    if(!QueryPerformanceFrequency(&frequency)||frequency.QuadPart<=0)return E_FAIL;
    uint64_t best_bound=UINT64_MAX,best_gpu=0,best_cpu=0;
    for(unsigned i=0;i<3;i++){
        LARGE_INTEGER before,after;uint8_t sample[24];
        if(!QueryPerformanceCounter(&before)||before.QuadPart<0)return E_FAIL;
        HRESULT hr=status(wh_rpc_call(&q->obj.parent->rpc,85,NULL,0,sample,sizeof(sample)));
        if(FAILED(hr))return hr;
        if(!QueryPerformanceCounter(&after)||after.QuadPart<0)return E_FAIL;
        uint64_t midpoint,bound;
        if(wh_get64(sample+8)&&wh_calibration_bracket((uint64_t)before.QuadPart,(uint64_t)after.QuadPart,
            (uint64_t)frequency.QuadPart,wh_get64(sample+16),&midpoint,&bound)&&bound<best_bound){
            best_bound=bound;best_gpu=wh_get64(sample);best_cpu=midpoint;
        }
        if(best_bound<=100000)break;
    }
    if(best_bound==UINT64_MAX)return E_FAIL;
    *gpu=best_gpu;*cpu=best_cpu;
    if(getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS"))
        fprintf(stderr,"V07 CLOCK_CALIBRATION bound_ns=%llu\n",(unsigned long long)best_bound);
    return S_OK;
}
static HRESULT WINAPI retail_queue_timestamp_frequency(RetailQueue *q,UINT64 *frequency){
    return queue_timestamp_frequency(q->core,frequency);
}
static HRESULT WINAPI retail_queue_clock_calibration(RetailQueue *q,UINT64 *gpu,UINT64 *cpu){
    return queue_clock_calibration(q->core,gpu,cpu);
}
typedef HRESULT (WINAPI *WhCopyPageMappings)(UINT,const WhPageBatch *,uint64_t,UINT);
static int page_mapping_read(void *ctx,const void *src,void *dst,size_t bytes){
    (void)ctx;SIZE_T got=0;
    return ReadProcessMemory(GetCurrentProcess(),src,dst,bytes,&got)&&got==bytes;
}
/* Correctness-first queue-ordered aperture transaction. Drain all prior
 * native work in this session before mutating CPU aliases. The existing
 * XMem callback retires stale backing watches. Do not promise completion
 * behind an unresolved guest queue dependency: that case requires a
 * pending-aperture registry shared by every CPU/GPU access route. */
static HRESULT WINAPI retail_copy_page_mappings(RetailQueue *queue,UINT count,
    const WhPageBatch *batches,uint64_t source,UINT pages,UINT flags){
    if(!queue||queue->vt!=retail_queue_vt||!queue->core)return E_INVALIDARG;
    if(flags)return E_NOTIMPL;
    WhPageSnapshot snapshot={0};
    int plan=wh_page_snapshot(&snapshot,count,batches,source,pages,page_mapping_read,NULL);
    if(plan!=WH_MAP_OK)return plan==WH_MAP_INVALID?E_INVALIDARG:E_OUTOFMEMORY;
    Queue *q=queue->core;Device *d=q->obj.parent;
    AcquireSRWLockExclusive(&scheduler_lock);
    HRESULT hr=q->head?E_NOTIMPL:ensure_xmem_subscription(d);
    WhCopyPageMappings apply=NULL;
    if(SUCCEEDED(hr)){
        apply=(WhCopyPageMappings)(Slot)GetProcAddress(d->xmem,"TuxBoxCopyPageMappings");
        if(!apply)hr=E_NOTIMPL;
    }
    if(SUCCEEDED(hr))hr=status(wh_rpc_call(&d->rpc,124,NULL,0,NULL,0));
    if(SUCCEEDED(hr))hr=apply(snapshot.count,snapshot.batches,source,pages);
    ReleaseSRWLockExclusive(&scheduler_lock);
    if(getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS"))
        fprintf(stderr,"V07 PAGE_MAPPING_BATCH batches=%u ranges=%u pages=%llu hr=%08lx\n",
          snapshot.count,snapshot.range_count,(unsigned long long)snapshot.changed_pages,(unsigned long)(uint32_t)hr);
    wh_page_snapshot_free(&snapshot);
    return hr;
}
static HRESULT WINAPI retail_queue_signal_x(RetailQueue *q,Fence *f,uint64_t value,UINT flush){
    if (flush!=0 && flush!=0x08000000) return E_NOTIMPL;
    return queue_signal(q->core,f,value);
}
static void retail_resource_trace(UINT slot,const D3D12_RESOURCE_DESC *desc,UINT initial,HRESULT hr){
    if(!getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS"))return;
    fprintf(stderr,"WORMHOLE_NATIVE_RESOURCE slot=%u dim=%u width=%llu height=%u format=%u layout=%u flags=%u initial=%u hr=%08lx\n",
            slot,desc?(UINT)desc->Dimension:0,desc?(unsigned long long)desc->Width:0,desc?desc->Height:0,
            desc?(UINT)desc->Format:0,desc?(UINT)desc->Layout:0,desc?(UINT)desc->Flags:0,initial,(unsigned long)hr);
}
static HRESULT retail_placement_result(const char *reason,uint64_t address,uint64_t bytes,
                                       uint64_t checked,HRESULT hr){
    if(getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS")){
        AcquireSRWLockShared(&vm_lock);
        uint64_t limit=vm_limit;
        ReleaseSRWLockShared(&vm_lock);
        fprintf(stderr,"WORMHOLE_NATIVE_PLACEMENT reason=%s address=%llx bytes=%llu checked=%llx vm_limit=%llx hr=%08lx\n",
                reason,(unsigned long long)address,(unsigned long long)bytes,(unsigned long long)checked,
                (unsigned long long)limit,(unsigned long)hr);
    }
    return hr;
}
/* Callers validate interval arithmetic before walking the process mappings. */
static const char *retail_mapping_error(uint64_t address,uint64_t bytes,uint64_t *checked){
    uint64_t end=address+bytes;
    for(uint64_t at=address;at<end;){
        *checked=at;
        MEMORY_BASIC_INFORMATION m;
        if(!VirtualQuery((void *)(uintptr_t)at,&m,sizeof(m)))
            return "query";
        if(m.State!=MEM_COMMIT && m.State!=MEM_RESERVE)
            return "unmapped";
        uint64_t base=(uint64_t)(uintptr_t)m.BaseAddress;
        if(base>at||m.RegionSize<=at-base||m.RegionSize>UINT64_MAX-base)
            return "region";
        at=base+m.RegionSize;
    }
    return NULL;
}
/* Called with addressed_lock held. Every stored extent has a checked end.
 * Linear projections must have one owner until the last resource reference. */
static int linear_overlap(Device *d,uint64_t address,uint64_t bytes,int linear){
    for(Resource *r=d->addressed_attachments;r;r=r->addressed_next){
        uint64_t size=r->xg_addressed?r->xg_bytes:r->attachment_bytes;
        if((linear||r->attachment_execution||(r->attachment_addressed&&(((unsigned)r->desc.Flags&WH_DEPTH_OPAQUE_HINT)||retail_addressed_color_desc(&r->desc)))||
            retail_linear_desc(&r->desc)||retail_microtile_execution_desc(&r->desc)||typed_mip_plane(&r->desc))&&address<r->guest_va+size&&r->guest_va<address+bytes)return 1;
    }
    if(linear)for(Resource *r=d->addressed_buffers;r;r=r->addressed_next)
        if(address<r->guest_va+r->desc.Width&&r->guest_va<address+bytes)return 1;
    return 0;
}
static HRESULT retail_address_buffer(Device *d,uint64_t address,const D3D12_RESOURCE_DESC *desc,
                                     D3D12_RESOURCE_STATES state,const D3D12_CLEAR_VALUE *clear,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12Resource,out);
    if(FAILED(hr))return hr;
    uint64_t bytes=desc?desc->Width:0;
    if(!desc||!address||address%4||bytes>UINT64_MAX-address)
        return retail_placement_result("invalid-range",address,bytes,address,E_INVALIDARG);
    D3D12_RESOURCE_DESC shape=*desc;
    if((unsigned)shape.Flags&~(0x20000u|D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS))
        return retail_placement_result("flags",address,bytes,address,E_NOTIMPL);
    shape.Flags=D3D12_RESOURCE_FLAG_NONE;
    if(clear||!default_buffer_desc(&shape))
        return retail_placement_result("shape",address,bytes,address,E_NOTIMPL);
    /* Slots 44 and 133 name a range already reserved by the title. Wine may
     * place it above the console GPU window. Validate the process reservation
     * here, and resolve XMem pages again when the resource is accessed. */
    uint64_t end=address+bytes,checked;
    const char *reason=retail_mapping_error(address,bytes,&checked);
    if(reason)return retail_placement_result(reason,address,bytes,checked,E_INVALIDARG);
    Resource *r=calloc(1,sizeof(*r));if(!r)return E_OUTOFMEMORY;
    r->backing=calloc(1,sizeof(*r->backing));
    if(!r->backing){free(r);return E_OUTOFMEMORY;}
    uint8_t input[8],result[8];wh_put64(input,bytes);
    hr=status(wh_rpc_call(&d->rpc,10,input,8,result,8));
    if(FAILED(hr)){
        free(r->backing);free(r);
        return retail_placement_result("host-buffer",address,bytes,end,hr);
    }
    AcquireSRWLockExclusive(&d->addressed_lock);
    if(linear_overlap(d,address,bytes,0)){
        ReleaseSRWLockExclusive(&d->addressed_lock);
        if(wh_rpc_call(&d->rpc,15,result,8,NULL,0))fatal("address buffer rollback failed");
        free(r->backing);free(r);return E_INVALIDARG;
    }
    init_obj(&r->obj,res_vt,RES,d);
    r->retail_addressed=1;r->guest_va=address;r->desc=*desc;r->state=state;
    r->id=wh_get64(result);
    r->heap=(D3D12_HEAP_PROPERTIES){.Type=D3D12_HEAP_TYPE_CUSTOM,.CPUPageProperty=D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
        .MemoryPoolPreference=D3D12_MEMORY_POOL_L0,.CreationNodeMask=1,.VisibleNodeMask=1};
    r->addressed_next=d->addressed_buffers;d->addressed_buffers=r;ReleaseSRWLockExclusive(&d->addressed_lock);
    *out=r;
    return retail_placement_result("mapped",address,bytes,end,S_OK);
}
static HRESULT retail_address_texture(Device *d,uint64_t address,const D3D12_RESOURCE_DESC *desc,
    D3D12_RESOURCE_STATES state,const D3D12_CLEAR_VALUE *clear,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12Resource,out);if(FAILED(hr))return hr;
    uint64_t bytes,align,checked=address;
    if(clear||!texture_state_with_resolve(desc,state,0)||FAILED(retail_xg_requirements(d,desc,&bytes,&align)))return E_NOTIMPL;
    if(!address||address%align||bytes>UINT64_MAX-address||retail_mapping_error(address,bytes,&checked))return E_INVALIDARG;
    Resource *r=calloc(1,sizeof(*r));if(!r)return E_OUTOFMEMORY;
    uint8_t result[8];
    AcquireSRWLockExclusive(&d->addressed_lock);
    if(linear_overlap(d,address,bytes,retail_linear_desc(desc)||retail_microtile_execution_desc(desc)||typed_mip_plane(desc))){ReleaseSRWLockExclusive(&d->addressed_lock);free(r);return E_INVALIDARG;}
    hr=retail_xg_create_native(d,desc,result);
    if(FAILED(hr)){ReleaseSRWLockExclusive(&d->addressed_lock);free(r);return hr;}
    init_obj(&r->obj,res_vt,RES,d);r->id=wh_get64(result);r->desc=*desc;r->state=state;r->guest_va=address;r->xg_addressed=1;r->xg_bytes=bytes;
    r->heap=(D3D12_HEAP_PROPERTIES){.Type=D3D12_HEAP_TYPE_CUSTOM,.CPUPageProperty=D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,.MemoryPoolPreference=D3D12_MEMORY_POOL_L0,.CreationNodeMask=1,.VisibleNodeMask=1};
    r->addressed_next=d->addressed_attachments;d->addressed_attachments=r;
    ReleaseSRWLockExclusive(&d->addressed_lock);
    *out=r;
    if(typed_mip_plane(desc)&&desc->MipLevels==1)
        fprintf(stderr,"V07 GENERAL_SINGLE_MIP_PLACED format=%u layout=%u width=%llu height=%u layers=%u bytes=%llu alignment=%llu state=%u\n",
            (UINT)desc->Format,(UINT)desc->Layout,(unsigned long long)desc->Width,desc->Height,(UINT)desc->DepthOrArraySize,
            (unsigned long long)bytes,(unsigned long long)align,(unsigned)state);
    if(retail_microtile_execution_desc(desc))fprintf(stderr,"V07 MICROTILE_PLACED width=%llu height=%u bytes=%llu alignment=%llu state=%u\n",
        (unsigned long long)desc->Width,desc->Height,(unsigned long long)bytes,(unsigned long long)align,(unsigned)state);
    fprintf(stderr,"V07 RETAIL_XG_PLACED bytes=%llu alignment=%llu\n",(unsigned long long)bytes,(unsigned long long)align);return S_OK;
}
/* UNKNOWN-layout render/depth attachments are native-owned, not CPU tiled
 * backing. Reserve the exact guest interval for the lifetime of the proxy;
 * no image contents or CPU alias synchronization are fabricated. */
static HRESULT retail_address_attachment(Device *d,uint64_t address,const D3D12_RESOURCE_DESC *desc,
    D3D12_RESOURCE_STATES state,const D3D12_CLEAR_VALUE *clear,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12Resource,out);if(FAILED(hr))return hr;
    const int generic=retail_addressed_color_desc(desc);
    if((!generic&&!retail_attachment_desc(desc))||!retail_attachment_clear(desc,clear))return E_NOTIMPL;
    if(generic){
        const UINT shader=D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE|D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
        if(!texture_desc(desc)||!(texture_state(state,1)||(state&&!(state&~shader)&&!(desc->Flags&D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE))||
            (state==D3D12_RESOURCE_STATE_UNORDERED_ACCESS&&(desc->Flags&D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS))))return E_NOTIMPL;
    }else if(!retail_attachment_state(desc,state))return E_NOTIMPL;
    uint64_t bytes,align,checked=address;
    if(generic){
        hr=native_texture_requirements(d,desc,&bytes,&align);if(FAILED(hr))return hr;
    }else{
        hr=retail_msaa_requirements(d,desc,&bytes,&align);if(FAILED(hr))return hr;
    }
    /* Xbox may place a default-aligned MSAA resource in a small alignment
     * range. Only the actual supported small requirements can authorize it. */
    D3D12_RESOURCE_DESC native=*desc;
    if(address%align&&desc->Alignment==0&&desc->SampleDesc.Count>1&&address%65536==0){
        native.Alignment=65536;hr=retail_msaa_requirements(d,&native,&bytes,&align);if(FAILED(hr))return hr;
    }
    if(!address||address%align||bytes>UINT64_MAX-address||retail_mapping_error(address,bytes,&checked))return E_INVALIDARG;
    Resource *r=calloc(1,sizeof(*r));if(!r)return E_OUTOFMEMORY;
    AcquireSRWLockExclusive(&d->addressed_lock);
    /* Candidate opaque depth ranges must not alias any projected or
     * addressed buffer/image. Native allocations never expose HTILE bytes. */
    const int opaque_depth=retail_depth_desc(desc)&&((unsigned)desc->Flags&WH_DEPTH_OPAQUE_HINT)!=0;
    if(linear_overlap(d,address,bytes,opaque_depth||generic)){ReleaseSRWLockExclusive(&d->addressed_lock);free(r);return E_INVALIDARG;}
    for(Resource *p=d->addressed_attachments;p;p=p->addressed_next){
        const uint64_t extent=p->attachment_addressed?p->attachment_bytes:(generic&&p->xg_addressed?p->xg_bytes:0);
        if(extent&&address<p->guest_va+extent&&p->guest_va<address+bytes){ReleaseSRWLockExclusive(&d->addressed_lock);free(r);return E_INVALIDARG;}
    }
    if(generic||opaque_depth)for(Resource *p=d->addressed_buffers;p;p=p->addressed_next){
        if(address<p->guest_va+p->desc.Width&&p->guest_va<address+bytes){
            ReleaseSRWLockExclusive(&d->addressed_lock);free(r);return E_INVALIDARG;
        }
    }
    uint8_t b[36],result[8];UINT packet;
    if(generic)packet=native_texture_wire(b,&native);
    else{retail_msaa_wire(b,&native);packet=28;}
    hr=status(wh_rpc_call(&d->rpc,generic?20:74,b,packet,result,8));
    if(FAILED(hr)){ReleaseSRWLockExclusive(&d->addressed_lock);free(r);return hr;}
    init_obj(&r->obj,res_vt,RES,d);r->id=wh_get64(result);r->desc=*desc;r->state=state;r->guest_va=address;
    r->attachment_addressed=1;r->attachment_bytes=bytes;
    r->heap=(D3D12_HEAP_PROPERTIES){.Type=D3D12_HEAP_TYPE_CUSTOM,.CPUPageProperty=D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,.MemoryPoolPreference=D3D12_MEMORY_POOL_L0,.CreationNodeMask=1,.VisibleNodeMask=1};
    r->addressed_next=d->addressed_attachments;d->addressed_attachments=r;
    ReleaseSRWLockExclusive(&d->addressed_lock);*out=r;
    if(generic)fprintf(stderr,"V07 ADDRESSED_COLOR_CREATED format=%u flags=%08x state=%u bytes=%llu alignment=%llu\n",
        (unsigned)desc->Format,(unsigned)desc->Flags,(unsigned)state,(unsigned long long)bytes,(unsigned long long)align);
    fprintf(stderr,"V07 ADDRESS_ATTACHMENT_CREATED format=%u samples=%u bytes=%llu alignment=%llu state=%u\n",(unsigned)desc->Format,desc->SampleDesc.Count,(unsigned long long)bytes,(unsigned long long)align,(unsigned)state);return S_OK;
}
static HRESULT retail_address_resource(Device *d,uint64_t address,const D3D12_RESOURCE_DESC *desc,
    D3D12_RESOURCE_STATES state,const D3D12_CLEAR_VALUE *clear,const GUID *iid,void **out){
    if(desc&&desc->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE1D&&!retail_xg_desc(desc)){
        fprintf(stderr,"V07 ADDRESS_1D_REJECT layout=%u format=%u reason=unverified-address-layout\n",(UINT)desc->Layout,(UINT)desc->Format);
        return E_NOTIMPL;
    }
    if(retail_attachment_desc(desc)||retail_addressed_color_desc(desc))return retail_address_attachment(d,address,desc,state,clear,iid,out);
    if(retail_xg_desc(desc)||retail_microtile_execution_desc(desc)||typed_mip_plane(desc))return retail_address_texture(d,address,desc,state,clear,iid,out);
    return retail_address_buffer(d,address,desc,state,clear,iid,out);
}
static HRESULT WINAPI retail_place_layout(Device *d,uint64_t address,const D3D12_RESOURCE_DESC *desc,
                                          uint32_t initial,const D3D12_CLEAR_VALUE *clear,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12Resource,out);
    if(SUCCEEDED(hr)){
        if(initial==WH_BARRIER_LAYOUT_UNDEFINED||initial==WH_BARRIER_LAYOUT_COMMON)
            hr=retail_address_resource(d,address,desc,D3D12_RESOURCE_STATE_COMMON,clear,iid,out);
        else if(retail_microtile_execution_desc(desc)||typed_mip_plane(desc)){
            D3D12_RESOURCE_STATES state;
            switch(initial){
            case 3:state=D3D12_RESOURCE_STATE_UNORDERED_ACCESS;break;
            case 6:state=D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE|D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;break;
            case WH_BARRIER_LAYOUT_COPY_SOURCE:state=D3D12_RESOURCE_STATE_COPY_SOURCE;break;
            case WH_BARRIER_LAYOUT_COPY_DEST:state=D3D12_RESOURCE_STATE_COPY_DEST;break;
            default:state=(D3D12_RESOURCE_STATES)UINT32_MAX;break;
            }
            hr=retail_address_texture(d,address,desc,state,clear,iid,out);
        }
        else if(retail_attachment_desc(desc)||retail_addressed_color_desc(desc)){
            D3D12_RESOURCE_STATES state;
            switch((UINT)initial){
            case 2:state=D3D12_RESOURCE_STATE_RENDER_TARGET;break;
            case 3:state=retail_addressed_color_desc(desc)?D3D12_RESOURCE_STATE_UNORDERED_ACCESS:(D3D12_RESOURCE_STATES)UINT32_MAX;break;
            case 4:state=D3D12_RESOURCE_STATE_DEPTH_WRITE;break;
            case 5:state=D3D12_RESOURCE_STATE_DEPTH_READ;break;
            case 6:state=D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE|D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;break;
            case 9:state=D3D12_RESOURCE_STATE_RESOLVE_SOURCE;break;
            default:state=(D3D12_RESOURCE_STATES)UINT32_MAX;break;
            }
            hr=retail_address_attachment(d,address,desc,state,clear,iid,out);
        }
        else if(retail_xg_desc(desc)&&(initial==WH_BARRIER_LAYOUT_COPY_SOURCE||initial==WH_BARRIER_LAYOUT_COPY_DEST))
            hr=retail_address_texture(d,address,desc,initial==WH_BARRIER_LAYOUT_COPY_SOURCE?D3D12_RESOURCE_STATE_COPY_SOURCE:D3D12_RESOURCE_STATE_COPY_DEST,clear,iid,out);
        else hr=E_NOTIMPL;
    }
    retail_resource_trace(133,desc,initial,hr);return hr;
}
static HRESULT WINAPI retail_place_state(Device *d,uint64_t address,const D3D12_RESOURCE_DESC *desc,
                                         D3D12_RESOURCE_STATES state,const D3D12_CLEAR_VALUE *clear,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12Resource,out);
    if(SUCCEEDED(hr)){
        switch(state){
        case D3D12_RESOURCE_STATE_RENDER_TARGET:case D3D12_RESOURCE_STATE_DEPTH_WRITE:case D3D12_RESOURCE_STATE_DEPTH_READ:
            hr=retail_address_attachment(d,address,desc,state,clear,iid,out);break;
        case D3D12_RESOURCE_STATE_COMMON:case D3D12_RESOURCE_STATE_GENERIC_READ:case D3D12_RESOURCE_STATE_COPY_SOURCE:
        case D3D12_RESOURCE_STATE_COPY_DEST:case D3D12_RESOURCE_STATE_UNORDERED_ACCESS:
            hr=retail_address_resource(d,address,desc,state,clear,iid,out);break;
        default:hr=E_NOTIMPL;break;
        }
    }
    retail_resource_trace(44,desc,(UINT)state,hr);return hr;
}
static HRESULT WINAPI retail_committed(Device *d,const D3D12_HEAP_PROPERTIES *heap,D3D12_HEAP_FLAGS flags,
    const D3D12_RESOURCE_DESC *desc,D3D12_RESOURCE_STATES state,const D3D12_CLEAR_VALUE *clear,const GUID *iid,void **out){
    HRESULT hr=create_resource(d,heap,flags,desc,state,clear,iid,out);
    retail_resource_trace(27,desc,(UINT)state,hr);return hr;
}
/* Device11 slot 127 adds an enhanced-barrier layout and format list to
 * committed creation. Translate only layouts represented by the native path. */
static HRESULT WINAPI retail_committed_layout(Device *d,const D3D12_HEAP_PROPERTIES *heap,D3D12_HEAP_FLAGS flags,
    const D3D12_RESOURCE_DESC *desc,uint32_t initial,const D3D12_CLEAR_VALUE *clear,
    void *session,UINT count,const DXGI_FORMAT *formats,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12Resource,out);
    if(FAILED(hr))return hr;
    if(!desc||!heap||(count&&!formats))hr=E_INVALIDARG;
    else if(session||count)hr=E_NOTIMPL;
    else {
        D3D12_RESOURCE_STATES state;
        switch(initial){
        case WH_BARRIER_LAYOUT_UNDEFINED:case WH_BARRIER_LAYOUT_COMMON:state=D3D12_RESOURCE_STATE_COMMON;break;
        case WH_BARRIER_LAYOUT_RENDER_TARGET:state=D3D12_RESOURCE_STATE_RENDER_TARGET;break;
        case (uint32_t)4:state=D3D12_RESOURCE_STATE_DEPTH_WRITE;break;
        case (uint32_t)5:state=D3D12_RESOURCE_STATE_DEPTH_READ;break;
        case (uint32_t)6:state=D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE|D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;break;
        case WH_BARRIER_LAYOUT_UNORDERED_ACCESS:state=D3D12_RESOURCE_STATE_UNORDERED_ACCESS;break;
        case WH_BARRIER_LAYOUT_COPY_SOURCE:state=D3D12_RESOURCE_STATE_COPY_SOURCE;break;
        case WH_BARRIER_LAYOUT_COPY_DEST:state=D3D12_RESOURCE_STATE_COPY_DEST;break;
        case WH_BARRIER_LAYOUT_GENERIC_READ:state=D3D12_RESOURCE_STATE_GENERIC_READ;break;
        default:hr=E_NOTIMPL;state=D3D12_RESOURCE_STATE_COMMON;break;
        }
        if(SUCCEEDED(hr))hr=create_resource(d,heap,flags,desc,state,clear,iid,out);
    }

    if(FAILED(hr)&&heap&&desc&&getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS"))
        fprintf(stderr,
            "V07 COMMITTED_REJECT heap=%u cpu=%u pool=%u creation=%u visible=%u heap_flags=0x%x initial=%u formats=%u protected=%d clear=%d hr=%08lx\n",
            (unsigned)heap->Type,
            (unsigned)heap->CPUPageProperty,
            (unsigned)heap->MemoryPoolPreference,
            heap->CreationNodeMask,heap->VisibleNodeMask,
            (unsigned)flags,(unsigned)initial,count,
            session!=NULL,clear!=NULL,(unsigned long)hr);
    retail_resource_trace(127,desc,initial,hr);return hr;
}
/* A layout query is valid before heap creation, including for heap types
 * whose retail storage or view methods are not yet implemented. */
static UINT WINAPI retail_descriptor_increment(Device *d,D3D12_DESCRIPTOR_HEAP_TYPE type){
    (void)d;
    UINT stride=(unsigned)type<D3D12_DESCRIPTOR_HEAP_TYPE_NUM_TYPES?WH_DESCRIPTOR_STRIDE:0;
    if (getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS"))
        fprintf(stderr,"WORMHOLE_NATIVE_DESCRIPTOR_INCREMENT type=%u bytes=%u\n",(unsigned)type,stride);
    return stride;
}
/* The title can supply its own base through XMem's allocation hook. It
 * matches both the descriptor tag and the exact byte count. The 32-byte
 * records are guest-writable; COM references never live in those records. */
static HRESULT retail_allocate_heap(Device *d,const D3D12_DESCRIPTOR_HEAP_DESC *desc,const GUID *iid,void **out){
    HRESULT hr=check_output(iid,&IID_ID3D12DescriptorHeap,out);
    if(FAILED(hr))return hr;
    if(!desc||!desc->NumDescriptors||(unsigned)desc->Type>=D3D12_DESCRIPTOR_HEAP_TYPE_NUM_TYPES||
       desc->NodeMask>1||(unsigned)desc->Flags>D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE)return E_INVALIDARG;
    if(desc->Flags&&desc->Type>=D3D12_DESCRIPTOR_HEAP_TYPE_RTV)return E_INVALIDARG;
    if(desc->Type==D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER&&desc->NumDescriptors>2048)return E_INVALIDARG;
    uint64_t bytes=(uint64_t)desc->NumDescriptors*WH_DESCRIPTOR_STRIDE;
    uint64_t capacity=runtime_resource_limit()/WH_DESCRIPTOR_STRIDE;
    if(desc->NumDescriptors>capacity)return E_OUTOFMEMORY;
    size_t tracked=desc->Type>=D3D12_DESCRIPTOR_HEAP_TYPE_RTV?desc->NumDescriptors:0;
    if(tracked>(SIZE_MAX-sizeof(Heap))/sizeof(Descriptor))return E_OUTOFMEMORY;
    Heap *h=calloc(1,sizeof(*h)+tracked*sizeof(Descriptor));
    if(!h)return E_OUTOFMEMORY;
    if(!GetModuleHandleExW(0,L"xmem.dll",&h->arena_module)){free(h);return E_NOTIMPL;}
    DescriptorAllocate allocate=(DescriptorAllocate)(Slot)GetProcAddress(h->arena_module,"XMemAlloc");
    h->free_arena=(DescriptorFree)(Slot)GetProcAddress(h->arena_module,"XMemFree");
    if(!allocate||!h->free_arena){FreeLibrary(h->arena_module);free(h);return E_NOTIMPL;}

    AcquireSRWLockExclusive(&d->heap_lock);
    if(d->descriptor_count>capacity-desc->NumDescriptors)hr=E_OUTOFMEMORY;
    else d->descriptor_count+=desc->NumDescriptors;
    ReleaseSRWLockExclusive(&d->heap_lock);
    if(FAILED(hr)){FreeLibrary(h->arena_module);free(h);return hr;}

    void *arena=allocate((SIZE_T)bytes,WH_DESCRIPTOR_ATTRIBUTES);
    if(!arena)hr=E_OUTOFMEMORY;
    else {
        h->base=(uintptr_t)arena;
        if(h->base>UINT64_MAX-bytes)hr=E_INVALIDARG;
    }
    if(SUCCEEDED(hr)){
        memset(arena,0,(size_t)bytes);
        h->desc=*desc;init_obj(&h->obj,heap_vt,HEAP,d);
        AcquireSRWLockExclusive(&d->heap_lock);
        h->next=d->heaps;d->heaps=h;
        ReleaseSRWLockExclusive(&d->heap_lock);
        *out=h;return S_OK;
    }
    if(arena)h->free_arena(arena,WH_DESCRIPTOR_ATTRIBUTES);
    AcquireSRWLockExclusive(&d->heap_lock);
    d->descriptor_count-=desc->NumDescriptors;
    ReleaseSRWLockExclusive(&d->heap_lock);
    FreeLibrary(h->arena_module);free(h);return hr;
}
static HRESULT WINAPI retail_create_descriptor_heap(Device *d,const D3D12_DESCRIPTOR_HEAP_DESC *desc,
                                                     const GUID *iid,void **out){
    HRESULT hr=retail_allocate_heap(d,desc,iid,out);
    if(desc&&getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS"))
        fprintf(stderr,"WORMHOLE_NATIVE_DESCRIPTOR_HEAP type=%u count=%u flags=%u node=%u hr=%08lx\n",
                (unsigned)desc->Type,desc->NumDescriptors,(unsigned)desc->Flags,desc->NodeMask,(unsigned long)hr);
    return hr;
}
/* A descriptor lives in guest memory and may subsequently be copied inline.
 * A null GFX10 buffer has zero address and record count. A null image has
 * zero address and format, a valid image type in word 3, and zero selects. */
static void reject_retail_view(UINT slot,UINT dimension,UINT format,int resource,int counter,const char *reason){
    fprintf(stderr,"WORMHOLE_NATIVE_VIEW_REJECT slot=%u dim=%u format=%u resource=%d counter=%d reason=%s\n",
            slot,dimension,format,resource,counter,reason);
    fatal("unsupported retail descriptor view");
}

/* GFX10 SQ_IMG_SAMP_WORD0..3, Mesa gfx10-rsrc.json and ac_descriptors.c.
 * Xbox 21-word field interpretation: reviewed TuxBox 11a278a views.rs.
 * This is a guest descriptor only: never a VkSampler handle. Unknown Xbox
 * words and exact console rounding/volume filtering are not qualified. */
static float sampler_float(uint32_t x){float v;memcpy(&v,&x,4);return v;}
static uint32_t sampler_lod(float x){
    if(x<=0.0f)return 0;
    if(x>=15.0f)return 3840;
    return (uint32_t)(x*256.0f+0.5f);
}
static const char *retail_sampler_record(const uint32_t *w,uint32_t record[8]){
    if(!w)return "null-description";
    if(w[1]>3||w[2]>3||w[3]>2||(w[1]==3)!=(w[2]==3))return "filter";
    if(w[5]>2||w[16]>8)return "reduction-or-comparison";
    static const uint32_t clamp[]={0,0,1,2,6,3}; /* D3D wrap,mirror,clamp,border,mirror_once */
    for(unsigned i=6;i<=8;i++)if(w[i]<1||w[i]>5)return "address-mode";
    float lo=sampler_float(w[9]),hi=sampler_float(w[10]);
    float bias1=sampler_float(w[11]),bias2=sampler_float(w[12]),bias=bias1+bias2;
    if(!isfinite(lo)||!isfinite(hi)||!isfinite(bias1)||!isfinite(bias2)||!isfinite(bias)||lo>hi)return "lod";
    float b[4];for(unsigned i=0;i<4;i++){b[i]=sampler_float(w[17+i]);if(!isfinite(b[i]))return "border-color";}
    uint32_t border=0;
    if(b[0]==0&&b[1]==0&&b[2]==0&&b[3]==0)border=0;
    else if(b[0]==0&&b[1]==0&&b[2]==0&&b[3]==1)border=1;
    else if(b[0]==1&&b[1]==1&&b[2]==1&&b[3]==1)border=2;
    else if(w[6]==4||w[7]==4||w[8]==4)return "custom-border-color";
    /* For the reviewed anisotropic profile, hardware ratios are powers of
     * two. Do not silently round a requested non-power-of-two anisotropy. */
    unsigned ratio=0,aniso=w[13]<1?1:w[13]>16?16:w[13];
    if(w[1]==3){if(aniso&(aniso-1))return "anisotropy";while(aniso>1){ratio++;aniso>>=1;}}
    unsigned cmp=w[16]?w[16]-1:0;
    unsigned reduction=(w[16]>1)?0:w[5];
    unsigned min=w[1]==3?3:w[1]==2?1:0,mag=w[2]==3?3:w[2]==2?1:0;
    unsigned mip=w[3]==2?2:1;
    /* TuxBox combines the two bias terms. Clamp to the GFX10 S5.8
     * interval before conversion, as Mesa does. */
    if(bias<-32.0f)bias=-32.0f;if(bias>31.0f)bias=31.0f;
    int32_t bias_fixed=(int32_t)(bias*256.0f+(bias<0?-0.5f:0.5f));
    uint32_t words[8]={clamp[w[6]]|(clamp[w[7]]<<3)|(clamp[w[8]]<<6)|(ratio<<9)|(cmp<<12)|((ratio>>1)<<16)|(ratio<<21)|(reduction<<29),
        sampler_lod(lo)|(sampler_lod(hi)<<12)|((ratio?ratio+6:0)<<24),
        ((uint32_t)bias_fixed&0x3fffu)|(mag<<20)|(min<<22)|(mip<<26)|(1u<<29),border<<30,0,0,0,0};
    memcpy(record,words,sizeof(words));return NULL;
}
static const char *retail_store_sampler(Device *d,D3D12_CPU_DESCRIPTOR_HANDLE dst,const uint32_t record[8]){
    AcquireSRWLockExclusive(&d->heap_lock);
    Heap *heap=heap_for_span(d,D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER,dst.ptr,1);
    if(!heap||!heap->free_arena){ReleaseSRWLockExclusive(&d->heap_lock);return "destination";}
    memcpy((void *)dst.ptr,record,WH_DESCRIPTOR_STRIDE);
    ReleaseSRWLockExclusive(&d->heap_lock);return NULL;
}
static void WINAPI retail_sampler(Device *d,const D3D12_SAMPLER_DESC *desc,D3D12_CPU_DESCRIPTOR_HANDLE dst){
    struct wh_sampler_filter f;
    if(!desc||!wh_sampler_filter(desc->Filter,desc->ComparisonFunc,desc->MaxAnisotropy,&f))
        fatal("unsupported retail standard sampler filter");
    uint32_t w[21]={0},record[8];
    w[1]=f.min;w[2]=f.mag;w[3]=f.mip;w[5]=f.reduction;
    w[6]=desc->AddressU;w[7]=desc->AddressV;w[8]=desc->AddressW;
    memcpy(&w[9],&desc->MinLOD,4);memcpy(&w[10],&desc->MaxLOD,4);
    memcpy(&w[11],&desc->MipLODBias,4);
    w[13]=f.aniso;w[16]=f.comparison;
    memcpy(&w[17],desc->BorderColor,sizeof(desc->BorderColor));
    const char *why=retail_sampler_record(w,record);
    if(!why)why=retail_store_sampler(d,dst,record);
    if(why){fprintf(stderr,"V07 SAMPLER_REJECT reason=%s\n",why);fatal("unsupported retail standard sampler");}
}
static void WINAPI retail_sampler_x(Device *d,const uint32_t *w,D3D12_CPU_DESCRIPTOR_HANDLE dst){
    static volatile LONG logged;
    if(w&&getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS")&&InterlockedIncrement(&logged)<=64){
        fprintf(stderr,"V07 SAMPLER_X_REQUEST min=%u mag=%u mip=%u reduction=%u address=%u,%u,%u lod=%g,%g bias=%g aniso=%u compare=%u unresolved=%u,%u,%u,%u\n",
          w[1],w[2],w[3],w[5],w[6],w[7],w[8],(double)sampler_float(w[9]),(double)sampler_float(w[10]),(double)(sampler_float(w[11])+sampler_float(w[12])),w[13],w[16],w[0],w[4],w[14],w[15]);fflush(stderr);
    }
    uint32_t record[8];const char *why=retail_sampler_record(w,record);
    if(!why)why=retail_store_sampler(d,dst,record);
    if(why){fprintf(stderr,"V07 SAMPLER_X_REJECT reason=%s\n",why);fflush(stderr);fatal("unsupported retail extended sampler");}
    if(getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS")&&logged<=64){fprintf(stderr,"V07 SAMPLER_X_CREATED execution_qualified=0\n");fflush(stderr);}
}
static void store_retail_view(Device *d,UINT slot,UINT dimension,UINT format,int has_resource,
                              D3D12_CPU_DESCRIPTOR_HANDLE dst,const uint32_t *record){
    AcquireSRWLockExclusive(&d->heap_lock);
    Heap *heap=heap_for_span(d,D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,dst.ptr,1);
    if(!heap||!heap->free_arena){
        ReleaseSRWLockExclusive(&d->heap_lock);
        reject_retail_view(slot,dimension,format,has_resource,0,"destination");
    }
    memcpy((void *)dst.ptr,record,WH_DESCRIPTOR_STRIDE);
    ReleaseSRWLockExclusive(&d->heap_lock);
}

static void write_retail_null(Device *d,UINT slot,UINT dimension,UINT format,D3D12_CPU_DESCRIPTOR_HANDLE dst){
    static const BYTE image_type[]={
        [D3D12_SRV_DIMENSION_TEXTURE1D]=8, [D3D12_SRV_DIMENSION_TEXTURE2D]=9,
        [D3D12_SRV_DIMENSION_TEXTURE3D]=10, [D3D12_SRV_DIMENSION_TEXTURECUBE]=11,
        [D3D12_SRV_DIMENSION_TEXTURECUBEARRAY]=11, [D3D12_SRV_DIMENSION_TEXTURE1DARRAY]=12,
        [D3D12_SRV_DIMENSION_TEXTURE2DARRAY]=13, [D3D12_SRV_DIMENSION_TEXTURE2DMS]=14,
        [D3D12_SRV_DIMENSION_TEXTURE2DMSARRAY]=15
    };
    uint32_t record[WH_DESCRIPTOR_STRIDE/sizeof(uint32_t)]={0};
    if(slot==17){
        /* Matches the title's inline zero-address, zero-size CBV. */
        record[1]=0x100000;
        record[3]=0x2403c;
    }else if(dimension!=D3D12_SRV_DIMENSION_BUFFER){
        static const BYTE uav_type[]={0,0,8,12,9,13,0,0,10};
        UINT type=slot==19?(dimension<sizeof(uav_type)?uav_type[dimension]:0):(dimension<sizeof(image_type)?image_type[dimension]:0);
        if(!type)reject_retail_view(slot,dimension,format,0,0,"dimension");
        record[3]=(uint32_t)type<<28;
    }

    store_retail_view(d,slot,dimension,format,0,dst,record);
    static LONG logged;
    if(getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS")&&InterlockedIncrement(&logged)<=32)
        fprintf(stderr,"WORMHOLE_NATIVE_NULL_VIEW slot=%u dim=%u format=%u\n",slot,dimension,format);
}

/* Retail V# metadata: CBVs are float4 rows, not raw byte records.
 * Rounded row storage must be mapped. Do not infer desktop 256-byte alignment.
 * Direct descriptor execution remains guarded pending address and bounds lowering. */
static const char *retail_cbv_record(uint64_t address,UINT size,uint32_t record[8]){
    const uint64_t limit=UINT64_C(1)<<48;
    if(!address||!size||size>65536)return "cbv-size-or-address";
    if(address&3)return "cbv-alignment";
    uint64_t rows=((uint64_t)size+15)/16,bytes=rows*16,checked=address;
    if(address>=limit||bytes>limit-address)return "cbv-address-range";
    const char *reason=retail_mapping_error(address,bytes,&checked);if(reason)return reason;
    uint32_t words[8]={(uint32_t)address,(uint32_t)(address>>32)|(16u<<16),(uint32_t)rows,
                       0xfacu|(77u<<12)|(1u<<24)|(1u<<28),0,0,0,0};
    memcpy(record,words,sizeof(words));return NULL;
}
static void WINAPI retail_cbv(Device *d,const D3D12_CONSTANT_BUFFER_VIEW_DESC *desc,D3D12_CPU_DESCRIPTOR_HANDLE dst){
    if(!desc||(!desc->BufferLocation&&!desc->SizeInBytes)){write_retail_null(d,17,1,0,dst);return;}
    uint32_t record[8];const char *reason=retail_cbv_record(desc->BufferLocation,desc->SizeInBytes,record);
    if(reason){fprintf(stderr,"V07 CBV_REJECT size=%u align_mod16=%u reason=%s\n",desc->SizeInBytes,(unsigned)(desc->BufferLocation&15),reason);reject_retail_view(17,1,0,desc->BufferLocation!=0,0,reason);return;}
    store_retail_view(d,17,1,0,1,dst,record);
    static volatile LONG logged;
    if(getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS")&&InterlockedIncrement(&logged)<=32){
        fprintf(stderr,"V07 CBV_CREATED size=%u rows=%u stride=16 align_mod16=%u execution_qualified=0\n",desc->SizeInBytes,record[2],(unsigned)(desc->BufferLocation&15));fflush(stderr);
    }
}
typedef struct {
    D3D12_SHADER_RESOURCE_VIEW_DESC view;
    uint64_t address;
} XboxAddressSrv;
_Static_assert(offsetof(XboxAddressSrv,address)==0x28,"Xbox addressed SRV address offset");

static void retail_raw_buffer(Device *d,UINT slot,const D3D12_RESOURCE_DESC *shape,uint64_t address,
                              DXGI_FORMAT format,uint64_t first,UINT elements,UINT stride,UINT flags,
                              D3D12_CPU_DESCRIPTOR_HANDLE dst){
    /* Both raw SRVs and raw UAVs count 32-bit elements. The GFX10 raw
     * buffer record counts bytes and incorporates FirstElement in its base. */
    uint64_t width=shape?shape->Width:0,bytes=(uint64_t)elements*4,checked=address;
    const char *reason=NULL;
    if(!shape || shape->Dimension!=D3D12_RESOURCE_DIMENSION_BUFFER)
        reason="resource-shape";
    else if(format!=DXGI_FORMAT_R32_TYPELESS || stride || flags!=D3D12_BUFFER_SRV_FLAG_RAW)
        reason="raw-format";
    else if(slot==19 && !(shape->Flags&D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS))
        reason="uav-flags";
    else if(!elements || bytes>UINT32_MAX || first>width/4 || bytes>width-first*4)
        reason="element-range";
    else if((address&3) || address>=(UINT64_C(1)<<48) || width>(UINT64_C(1)<<48)-address)
        reason="address-range";
    else if(address)
        reason=retail_mapping_error(address+first*4,bytes,&checked);
    if(reason){
        fprintf(stderr,"WORMHOLE_NATIVE_RAW_VIEW_REJECT slot=%u address=%llx width=%llu first=%llu elements=%u format=%u stride=%u flags=%u checked=%llx reason=%s\n",
                slot,(unsigned long long)address,(unsigned long long)width,(unsigned long long)first,
                elements,(unsigned)format,stride,flags,(unsigned long long)checked,reason);
        fatal("unsupported retail raw buffer view");
    }
    uint32_t record[WH_DESCRIPTOR_STRIDE/sizeof(uint32_t)]={0};
    if(address){
        uint64_t base=address+first*4;
        record[0]=(uint32_t)base;
        record[1]=(uint32_t)(base>>32);
        record[2]=(uint32_t)bytes;
        /* GFX10 raw SRD, zero stride, XYZW, 32_FLOAT carrier, resource level 1,
         * byte-based OOB selection. Raw load/store instructions preserve bits. */
        record[3]=0xfacu|(22u<<12)|(1u<<24)|(3u<<28);
    }
    store_retail_view(d,slot,D3D12_SRV_DIMENSION_BUFFER,format,address!=0,dst,record);
    static LONG logged;
    if(getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS") && InterlockedIncrement(&logged)<=32)
        fprintf(stderr,"WORMHOLE_NATIVE_RAW_VIEW slot=%u address=%llx width=%llu first=%llu elements=%u\n",
                slot,(unsigned long long)address,(unsigned long long)width,(unsigned long long)first,elements);
}
/* GFX10 SQ_BUF_RSRC: structured SRVs count elements in NUM_RECORDS and
 * use OOB_SELECT=0 to check both index and in-element offset. Untyped
 * dword loads use the same 32_FLOAT carrier as the raw-buffer path. */
static const char *retail_buffer_srv_record(const D3D12_RESOURCE_DESC *shape,uint64_t address,
                                            const D3D12_SHADER_RESOURCE_VIEW_DESC *view,uint32_t record[8]){
    const D3D12_BUFFER_SRV *v=&view->Buffer;
    if(!shape||shape->Dimension!=D3D12_RESOURCE_DIMENSION_BUFFER)return "resource-shape";
    if(view->Format==DXGI_FORMAT_UNKNOWN)
        return wh_structured_buffer_record(shape->Width,address,v->FirstElement,v->NumElements,
            v->StructureByteStride,WH_STRUCTURED_STRIDE_MAX,
            !(shape->Flags&D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE),v->Flags,record,retail_mapping_error);
    return wh_typed_buffer_record(shape->Width,address,v->FirstElement,v->NumElements,
        view->Format,v->StructureByteStride,!(shape->Flags&D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE),
        v->Flags,record,retail_mapping_error);
}

static void retail_buffer_srv(Device *d,UINT slot,const D3D12_RESOURCE_DESC *shape,uint64_t address,
                              const D3D12_SHADER_RESOURCE_VIEW_DESC *view,D3D12_CPU_DESCRIPTOR_HANDLE dst,
                              const void *caller){
    const D3D12_BUFFER_SRV *v=&view->Buffer;
    unsigned typed_bytes;
    if(view->Format!=DXGI_FORMAT_UNKNOWN&&!wh_typed_buffer_format(view->Format,&typed_bytes)){
        retail_raw_buffer(d,slot,shape,address,view->Format,v->FirstElement,v->NumElements,
                          v->StructureByteStride,v->Flags,dst);
        return;
    }
    uint32_t record[8];
    const char *reason=retail_buffer_srv_record(shape,address,view,record);
    if(view->Format==DXGI_FORMAT_UNKNOWN&&getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS")){
        static LONG logged;
        if(reason||InterlockedIncrement(&logged)<=32){
            MEMORY_BASIC_INFORMATION region;
            if(VirtualQuery(caller,&region,sizeof(region))&&region.AllocationBase==GetModuleHandleW(NULL))
                fprintf(stderr,"V07 STRUCTURED_SRV_CALL slot=%u return_rva=%llx stride=%u first=%llu elements=%u rejected=%d\n",
                        slot,(unsigned long long)((uintptr_t)caller-(uintptr_t)region.AllocationBase),
                        v->StructureByteStride,(unsigned long long)v->FirstElement,v->NumElements,reason!=NULL);
        }
    }
    if(reason){reject_retail_view(slot,D3D12_SRV_DIMENSION_BUFFER,view->Format,address!=0,0,reason);return;}
    store_retail_view(d,slot,D3D12_SRV_DIMENSION_BUFFER,view->Format,1,dst,record);
    if(view->Format!=DXGI_FORMAT_UNKNOWN&&getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS")){
        fprintf(stderr,"V07 TYPED_BUFFER_SRV slot=%u format=%u elements=%u execution_qualified=0\n",slot,(UINT)view->Format,v->NumElements);
    }
    if(view->Format==DXGI_FORMAT_R16_UINT&&slot==70&&getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS")){
        static LONG logged;
        if(InterlockedIncrement(&logged)<=32)
            fprintf(stderr,"V07 TYPED_SRV slot=70 format=57 width=%llu first=%llu elements=%u stride=2 execution_qualified=0\n",
                    (unsigned long long)shape->Width,(unsigned long long)v->FirstElement,v->NumElements);
    }
}
/* Address-only single-mip XG R8 and RGBA8 SRVs. Guest T# metadata only.
 * Mesa gfx10-rsrc.json: IMG_FORMAT_8_UNORM=1, IMG_FORMAT_8_8_8_8_UNORM=56.
 * XG layout 0x105 / swizzle 5. Native sampling still requires live import. */
static int retail_layer_range(UINT total,UINT base,UINT count){return count&&base<total&&count<=total-base;}
static int retail_cube_range(UINT total,UINT base,UINT cubes,UINT *faces){
    if(base%6||!cubes||cubes>UINT32_MAX/6)return 0;
    *faces=cubes*6;return retail_layer_range(total,base,*faces);
}
static const char *retail_xg_srv_words(const D3D12_RESOURCE_DESC *shape,uint64_t address,UINT mapping,UINT kind,UINT base,UINT count,uint32_t record[8]){
    const uint64_t limit=UINT64_C(1)<<48;
    const int micro=retail_microtile_execution_desc(shape);
    const size_t bytes=micro?(size_t)((shape->Width+7)/8)*((shape->Height+7)/8)*256:retail_xg_bytes(shape);
    if(!bytes)return "xg-resource-profile";
    if(!address||address%(micro?256:4096)||address>=limit||bytes>limit-address)return "address-range";
    if((mapping&~0xfffu)!=0x1000u)return "component-mapping";
    unsigned element_bytes,components;
    const uint32_t format=retail_typed_format(shape->Format,&element_bytes,&components);
    if(!format)return "xg-format";
    uint32_t selectors[6]={0,0,0,1,0,1};
    for(unsigned i=0;i<components;i++)selectors[i]=4u+i;
    uint32_t select=0;
    for(unsigned i=0;i<4;i++){
        unsigned m=(mapping>>(3*i))&7u;
        if(m>=6)return "component-mapping";
        select|=selectors[m]<<(3*i);
    }
    if(!retail_layer_range(shape->DepthOrArraySize,base,count))return "layer-range";
    if(kind==11&&(base%6||count%6||shape->Width!=shape->Height))return "cube-range";
    const uint32_t layerword=(kind==10||kind==11||kind==13)?(base+count-1u)|(base<<16):0u;
    const uint32_t w=(uint32_t)shape->Width-1,h=shape->Height-1;
    uint32_t words[8]={(uint32_t)(address>>8),((uint32_t)(address>>40)&255u)|(format<<20)|((w&3u)<<30),
        0x80000000u|(h<<14)|(w>>2),(kind<<28)|((micro?2u:5u)<<20)|select,layerword,4u<<20,0,0};
    memcpy(record,words,sizeof(words));return NULL;
}
static void retail_xg_address_srv(Device *d,const D3D12_RESOURCE_DESC *shape,const XboxAddressSrv *desc,
                                  D3D12_CPU_DESCRIPTOR_HANDLE dst){
    const char *reason=NULL;uint32_t record[8];uint64_t bytes=0,alignment=0,checked=desc->address;
    const int volume=desc->view.ViewDimension==D3D12_SRV_DIMENSION_TEXTURE3D;
    UINT kind=0,first=0,levels=0,plane=0,base=0,count=shape?shape->DepthOrArraySize:0;FLOAT lod=0;int shape_ok=0;
    if(shape)switch(desc->view.ViewDimension){
    case D3D12_SRV_DIMENSION_TEXTURE3D:kind=10;first=desc->view.Texture3D.MostDetailedMip;levels=desc->view.Texture3D.MipLevels;lod=desc->view.Texture3D.ResourceMinLODClamp;shape_ok=shape->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE3D;break;
    case D3D12_SRV_DIMENSION_TEXTURE2D:kind=9;first=desc->view.Texture2D.MostDetailedMip;levels=desc->view.Texture2D.MipLevels;plane=desc->view.Texture2D.PlaneSlice;lod=desc->view.Texture2D.ResourceMinLODClamp;shape_ok=shape->DepthOrArraySize==1;break;
    case D3D12_SRV_DIMENSION_TEXTURE2DARRAY:kind=13;first=desc->view.Texture2DArray.MostDetailedMip;levels=desc->view.Texture2DArray.MipLevels;plane=desc->view.Texture2DArray.PlaneSlice;lod=desc->view.Texture2DArray.ResourceMinLODClamp;base=desc->view.Texture2DArray.FirstArraySlice;count=desc->view.Texture2DArray.ArraySize;shape_ok=retail_layer_range(shape->DepthOrArraySize,base,count);break;
    case D3D12_SRV_DIMENSION_TEXTURECUBE:kind=11;first=desc->view.TextureCube.MostDetailedMip;levels=desc->view.TextureCube.MipLevels;lod=desc->view.TextureCube.ResourceMinLODClamp;count=6;shape_ok=shape->Width==shape->Height&&retail_layer_range(shape->DepthOrArraySize,0,count);break;
    case D3D12_SRV_DIMENSION_TEXTURECUBEARRAY:kind=11;first=desc->view.TextureCubeArray.MostDetailedMip;levels=desc->view.TextureCubeArray.MipLevels;lod=desc->view.TextureCubeArray.ResourceMinLODClamp;base=desc->view.TextureCubeArray.First2DArrayFace;shape_ok=shape->Width==shape->Height&&retail_cube_range(shape->DepthOrArraySize,base,desc->view.TextureCubeArray.NumCubes,&count);break;
    default:break;
    }
    if(shape&&getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS")){
        fprintf(stderr,"V07 XG_ADDRESS_SRV_REQUEST dim=%u width=%llu height=%u slices=%u mips=%u format=%u layout=%u flags=%08x alignment=%llu mapping=%u first_mip=%u view_mips=%u plane=%u lod=%g\n",
            (unsigned)shape->Dimension,(unsigned long long)shape->Width,shape->Height,(unsigned)shape->DepthOrArraySize,(unsigned)shape->MipLevels,
            (unsigned)shape->Format,(unsigned)shape->Layout,(unsigned)shape->Flags,(unsigned long long)shape->Alignment,
            desc->view.Shader4ComponentMapping,first,levels,plane,(double)lod);fflush(stderr);
    }
    const int micro=retail_microtile_execution_desc(shape);
    if(!shape_ok||(!retail_xg_desc(shape)&&!micro)||desc->view.Format!=shape->Format||shape->Dimension!=(volume?D3D12_RESOURCE_DIMENSION_TEXTURE3D:D3D12_RESOURCE_DIMENSION_TEXTURE2D))reason="xg-resource-profile";
    else if(first||(levels!=1&&levels!=UINT32_MAX)||plane||lod!=0.0f)reason="xg-view-profile";
    else if((reason=retail_xg_srv_words(shape,desc->address,desc->view.Shader4ComponentMapping,kind,base,count,record))!=NULL){}
    else if(FAILED(retail_xg_requirements(d,shape,&bytes,&alignment))||
        bytes!=(micro?((shape->Width+7)/8)*((shape->Height+7)/8)*256:retail_xg_bytes(shape))||alignment!=(micro?256:4096))reason="xg-requirements";
    else reason=retail_mapping_error(desc->address,bytes,&checked);
    if(reason){reject_retail_view(70,desc->view.ViewDimension,desc->view.Format,desc->address!=0,0,reason);return;}
    store_retail_view(d,70,desc->view.ViewDimension,desc->view.Format,1,dst,record);
    fprintf(stderr,"V07 XG_ADDRESS_SRV_CREATED bytes=%llu alignment=%llu execution_qualified=0\n",(unsigned long long)bytes,(unsigned long long)alignment);
    if(volume)fprintf(stderr,"V07 XG_VOLUME_ADDRESS_SRV format=%u width=%llu height=%u depth=%u execution_qualified=0\n",(unsigned)shape->Format,(unsigned long long)shape->Width,shape->Height,(unsigned)shape->DepthOrArraySize);
    if(!volume&&shape->DepthOrArraySize==1&&shape->Format==DXGI_FORMAT_R8G8B8A8_UNORM)fprintf(stderr,"V07 XG_RGBA_ADDRESS_SRV_CREATED bytes=4096 alignment=4096 execution_qualified=0\n");
    if(!volume&&shape->DepthOrArraySize>1)fprintf(stderr,"V07 ADDRESS_LAYER_VIEW format=%u kind=%u dimension=%u base=%u count=%u total=%u execution_qualified=0\n",(UINT)shape->Format,kind,(UINT)desc->view.ViewDimension,base,count,(UINT)shape->DepthOrArraySize);
    if(!volume&&shape->DepthOrArraySize>1)fprintf(stderr,"V07 ARRAY_ADDRESS_SRV format=%u kind=%u layers=%u execution_qualified=0\n",(UINT)shape->Format,kind,(UINT)shape->DepthOrArraySize);
    fprintf(stderr,"V07 TYPED_ADDRESS_SRV format=%u width=%llu height=%u bytes=%llu execution_qualified=0\n",
        (unsigned)shape->Format,(unsigned long long)shape->Width,shape->Height,(unsigned long long)bytes);
    fflush(stderr);
}
/* Each view must cover the whole linear resource. A scalar 1D view has
 * no layer fields and uses GFX10 SQ_RSRC_IMG_1D (8). */
static UINT retail_linear_srv_kind(const D3D12_RESOURCE_DESC *shape,const D3D12_SHADER_RESOURCE_VIEW_DESC *view){
    if(!view)return 0;
    UINT first,levels,kind;
    FLOAT lod;
    switch(view->ViewDimension){
    case D3D12_SRV_DIMENSION_TEXTURE1D:
        if(shape->Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE1D||shape->DepthOrArraySize!=1)return 0;
        first=view->Texture1D.MostDetailedMip;levels=view->Texture1D.MipLevels;
        lod=view->Texture1D.ResourceMinLODClamp;kind=8;break;
    case D3D12_SRV_DIMENSION_TEXTURE1DARRAY:
        if(shape->Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE1D||view->Texture1DArray.FirstArraySlice||
           view->Texture1DArray.ArraySize!=shape->DepthOrArraySize)return 0;
        first=view->Texture1DArray.MostDetailedMip;levels=view->Texture1DArray.MipLevels;
        lod=view->Texture1DArray.ResourceMinLODClamp;kind=12;break;
    case D3D12_SRV_DIMENSION_TEXTURE2DARRAY:
        if(shape->Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE2D||view->Texture2DArray.FirstArraySlice||
           view->Texture2DArray.ArraySize!=1||view->Texture2DArray.PlaneSlice)return 0;
        first=view->Texture2DArray.MostDetailedMip;levels=view->Texture2DArray.MipLevels;
        lod=view->Texture2DArray.ResourceMinLODClamp;kind=13;break;
    default:return 0;
    }
    return !first&&lod==0&&(levels==shape->MipLevels||levels==UINT32_MAX)?kind:0;
}
static void WINAPI retail_address_srv(Device *d,const D3D12_RESOURCE_DESC *shape,const XboxAddressSrv *desc,
                                      D3D12_CPU_DESCRIPTOR_HANDLE dst){
    if(shape&&(shape->Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE1D||retail_linear_desc(shape))){
        const UINT kind=retail_linear_srv_kind(shape,desc?&desc->view:NULL);
        uint64_t bytes=0,align=0,checked=0;unsigned texel,channels;
        int invalid=!kind||!retail_linear_desc(shape)||desc->view.Format!=shape->Format||
           desc->view.Shader4ComponentMapping!=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING||
           FAILED(retail_xg_requirements(d,shape,&bytes,&align))||!desc->address||desc->address%align||
           desc->address>=(UINT64_C(1)<<48)||bytes>(UINT64_C(1)<<48)-desc->address||
           retail_mapping_error(desc->address,bytes,&checked);
        if(desc&&desc->view.ViewDimension==D3D12_SRV_DIMENSION_TEXTURE1D&&getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS")){
            static LONG reported;
            if(invalid||InterlockedIncrement(&reported)<=16){
                const void *caller=__builtin_return_address(0);
                MEMORY_BASIC_INFORMATION region;
                if(VirtualQuery(caller,&region,sizeof(region))){
                    char module[MAX_PATH];
                    DWORD n=GetModuleFileNameA((HMODULE)region.AllocationBase,module,sizeof(module));
                    const char *name=n&&n<sizeof(module)?strrchr(module,'\\'):NULL;
                    fprintf(stderr,"V07 LINEAR_SRV_CALL slot=70 caller=%s return_rva=%llx format=%u mapping=%u first_mip=%u levels=%u lod=%g rejected=%d\n",
                            name?name+1:"unknown",(unsigned long long)((uintptr_t)caller-(uintptr_t)region.AllocationBase),
                            (UINT)desc->view.Format,desc->view.Shader4ComponentMapping,desc->view.Texture1D.MostDetailedMip,
                            desc->view.Texture1D.MipLevels,(double)desc->view.Texture1D.ResourceMinLODClamp,invalid);
                }
            }
        }
        if(invalid){
            reject_retail_view(70,desc?desc->view.ViewDimension:0,shape->Format,desc&&desc->address,0,"unverified-linear-address-view");return;
        }
        UINT format=retail_linear_format(shape,&texel,&channels),select=0;
        if(shape->Format==DXGI_FORMAT_A8_UNORM){
            /* GFX10's physical single component is X; logical alpha is A. */
            select=4u<<9;
        }else for(UINT c=0;c<4;c++)select|=(c<channels?4+c:c==3?1u:0u)<<(3*c);
        UINT w=(UINT)shape->Width-1,last=shape->MipLevels-1;
        uint32_t record[8]={(uint32_t)(desc->address>>8),(uint32_t)(desc->address>>40)|(format<<20)|((w&3)<<30),
            0x80000000u|((shape->Height-1)<<14)|(w>>2),(kind<<28)|(last<<16)|select,
            shape->DepthOrArraySize-1u,0x80400000u|(last<<4),0,0};
        store_retail_view(d,70,desc->view.ViewDimension,shape->Format,1,dst,record);return;
    }
    if(shape&&desc&&getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS")&&desc->view.Format==DXGI_FORMAT_R9G9B9E5_SHAREDEXP){
        fprintf(stderr,"V07 PACKED_HDR_ADDRESS_SRV dim=%u width=%llu height=%u layers=%u mips=%u format=%u layout=%u flags=%08x alignment=%llu view_dim=%u mapping=%u\n",
            (UINT)shape->Dimension,(unsigned long long)shape->Width,shape->Height,(UINT)shape->DepthOrArraySize,(UINT)shape->MipLevels,(UINT)shape->Format,(UINT)shape->Layout,(UINT)shape->Flags,(unsigned long long)shape->Alignment,(UINT)desc->view.ViewDimension,desc->view.Shader4ComponentMapping);
        fflush(stderr);
    }
    unsigned element_bytes,components;
    if(desc&&(desc->view.ViewDimension==D3D12_SRV_DIMENSION_TEXTURE2D||desc->view.ViewDimension==D3D12_SRV_DIMENSION_TEXTURE3D||desc->view.ViewDimension==D3D12_SRV_DIMENSION_TEXTURE2DARRAY||desc->view.ViewDimension==D3D12_SRV_DIMENSION_TEXTURECUBE||desc->view.ViewDimension==D3D12_SRV_DIMENSION_TEXTURECUBEARRAY)&&
       retail_typed_format(desc->view.Format,&element_bytes,&components)){
        retail_xg_address_srv(d,shape,desc,dst);return;
    }
    if(!desc || desc->view.ViewDimension!=D3D12_SRV_DIMENSION_BUFFER ||
       desc->view.Shader4ComponentMapping!=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING)
        reject_retail_view(70,desc?desc->view.ViewDimension:0,desc?desc->view.Format:0,
                           desc&&desc->address,0,"address-srv");
    retail_buffer_srv(d,70,shape,desc->address,&desc->view,dst,__builtin_return_address(0));
}

/* Publish only records authorized by the actual native image store.
 * Access 1 is sampled, access 2 is storage. The returned descriptor
 * identity is opaque and must not be used as a GPU virtual address. */
static HRESULT retail_image_record(
    Device *d,Resource *r,UINT slot,UINT format,uint32_t record[8]
){
    if(!r||r->obj.parent!=d||r->obj.kind!=RES||!r->id||
       r->desc.Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE2D||
       r->desc.Format!=DXGI_FORMAT_R8G8B8A8_UNORM||
       format!=DXGI_FORMAT_R8G8B8A8_UNORM||
       r->desc.DepthOrArraySize!=1||r->desc.MipLevels!=1||
       r->desc.SampleDesc.Count!=1||r->desc.SampleDesc.Quality||
       r->desc.Layout!=D3D12_TEXTURE_LAYOUT_UNKNOWN||
       (unsigned)r->desc.Flags!=0x00300005u||
       (slot!=18&&slot!=19))
        return E_INVALIDARG;

    uint8_t input[12];
    wh_put64(input,r->id);
    wh_put32(input+8,slot==18?1:2);

    return status(wh_rpc_call(
        &d->rpc,61,input,sizeof(input),
        (uint8_t *)record,32
    ));
}

/* Exact view format compatibility. Depth/stencil plane views are not
 * arbitrary typeless reinterpretation. The native host independently checks
 * the VkImage format and creates the requested aspect-only VkImageView. */
static int retail_view_format(const D3D12_RESOURCE_DESC *r,DXGI_FORMAT f){
    if(retail_depth_desc(r))switch((unsigned)r->Format){
        case 19:case 20:return f==(DXGI_FORMAT)21||f==(DXGI_FORMAT)22;
        case 39:case 40:return f==DXGI_FORMAT_R32_FLOAT;
        case 44:case 45:return f==(DXGI_FORMAT)46||f==(DXGI_FORMAT)47;
        case 53:case 55:return f==DXGI_FORMAT_R16_UNORM;
        default:return 0;
    }
    return r->Format==f;
}
static HRESULT retail_native_image_record(Device *d,Resource *r,UINT access,DXGI_FORMAT format,UINT mapping,UINT kind,UINT base,UINT count,UINT mip,UINT levels,uint32_t record[8]){
    if(!r||!child(&r->obj,d,RES)||!r->id||!levels||mip>=r->desc.MipLevels||levels>(UINT)r->desc.MipLevels-mip||r->desc.SampleDesc.Quality||
       !image_dimension(r->desc.Dimension)||
       !retail_view_format(&r->desc,format)||((mapping&~0xfffu)!=0x1000u))return E_INVALIDARG;
    for(unsigned i=0;i<4;i++)if(((mapping>>(3*i))&7)>5)return E_INVALIDARG;
    if(access==1){if(r->desc.Flags&D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE)return E_INVALIDARG;}
    else if(access==2){if(!(r->desc.Flags&D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)||r->desc.SampleDesc.Count!=1||mapping!=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING)return E_INVALIDARG;}
    else return E_INVALIDARG;
    if(!retail_layer_range(r->desc.DepthOrArraySize,base,count))return E_INVALIDARG;
    if(kind==8||kind==12){
        if(r->desc.Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE1D||(kind==8&&(r->desc.DepthOrArraySize!=1||base||count!=1)))return E_INVALIDARG;
    }else if(kind==10){if(r->desc.Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE3D||r->desc.SampleDesc.Count!=1||base||count!=r->desc.DepthOrArraySize)return E_INVALIDARG;}
    else if(r->desc.Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE2D||
       ((kind==9||kind==14)&&(r->desc.DepthOrArraySize!=1||base||count!=1))||
       ((kind==11||kind==16)&&(base%6||count%6||(kind==11&&count!=6)||r->desc.Width!=r->desc.Height||access!=1))||
       ((kind==9||kind==11||kind==13||kind==16)?r->desc.SampleDesc.Count!=1:(kind==14||kind==15)?r->desc.SampleDesc.Count<=1:1))return E_INVALIDARG;
    // Preserve the established descriptor identity for the legacy pipeline.
    if(kind==9&&r->desc.MipLevels==1&&mapping==D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING&&format==DXGI_FORMAT_R8G8B8A8_UNORM&&
       (unsigned)r->desc.Flags==0x00300005u&&r->desc.Layout==D3D12_TEXTURE_LAYOUT_UNKNOWN)
        return retail_image_record(d,r,access==1?18:19,format,record);
    uint8_t input[40];wh_put64(input,r->id);wh_put32(input+8,access);wh_put32(input+12,(UINT)format);wh_put32(input+16,mapping);wh_put32(input+20,kind);wh_put32(input+24,base);wh_put32(input+28,count);
    wh_put32(input+32,mip);wh_put32(input+36,levels);
    HRESULT hr=status(wh_rpc_call(&d->rpc,61,input,(kind==8||kind==12||r->desc.MipLevels>1)?40:32,(uint8_t *)record,32));
    if(SUCCEEDED(hr)){
        hr=register_native_view_owner(d,r);
        fprintf(stderr,"V07 NATIVE_VIEW_CREATED format=%u kind=%u access=%u samples=%u execution_qualified=0\n",(UINT)format,kind,access,r->desc.SampleDesc.Count);fflush(stderr);
    }
    return hr;
}
static int retail_full_mip(UINT first,UINT levels,FLOAT lod){return !first&&(levels==1||levels==UINT32_MAX)&&lod==0.0f;}
static void WINAPI retail_srv(Device *d,Resource *r,const D3D12_SHADER_RESOURCE_VIEW_DESC *desc,D3D12_CPU_DESCRIPTOR_HANDLE dst){
    if(r&&r->obj.parent==d&&r->retail_addressed&&desc&&desc->ViewDimension==D3D12_SRV_DIMENSION_BUFFER&&desc->Shader4ComponentMapping==D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING){
        retail_buffer_srv(d,18,&r->desc,r->guest_va,desc,dst,__builtin_return_address(0));
        return;
    }
    if(r&&r->desc.Dimension!=D3D12_RESOURCE_DIMENSION_BUFFER){
        D3D12_SHADER_RESOURCE_VIEW_DESC inferred={0};
        if(!desc){
            if(retail_depth_desc(&r->desc))reject_retail_view(18,0,r->desc.Format,1,0,"depth-view-format-required");
            inferred.Format=r->desc.Format;inferred.Shader4ComponentMapping=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING;
            if(r->desc.Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE1D){
                if(r->desc.DepthOrArraySize==1){inferred.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE1D;inferred.Texture1D.MipLevels=r->desc.MipLevels;}
                else{inferred.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE1DARRAY;inferred.Texture1DArray.MipLevels=r->desc.MipLevels;inferred.Texture1DArray.ArraySize=r->desc.DepthOrArraySize;}
            }else if(r->desc.Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE3D){inferred.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE3D;inferred.Texture3D.MipLevels=1;}
            else if(r->desc.SampleDesc.Count>1)inferred.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE2DMS;
            else if(r->desc.DepthOrArraySize>1){inferred.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE2DARRAY;inferred.Texture2DArray.MipLevels=r->desc.MipLevels;inferred.Texture2DArray.ArraySize=r->desc.DepthOrArraySize;}
            else{inferred.ViewDimension=D3D12_SRV_DIMENSION_TEXTURE2D;inferred.Texture2D.MipLevels=r->desc.MipLevels;}
            desc=&inferred;
        }
        UINT kind=0,base=0,count=r->desc.DepthOrArraySize,mip=0,levels=1;int valid=0;
        switch(desc->ViewDimension){
            case D3D12_SRV_DIMENSION_TEXTURE1D:
                kind=8;mip=desc->Texture1D.MostDetailedMip;levels=desc->Texture1D.MipLevels;valid=desc->Texture1D.ResourceMinLODClamp==0;break;
            case D3D12_SRV_DIMENSION_TEXTURE1DARRAY:
                kind=12;mip=desc->Texture1DArray.MostDetailedMip;levels=desc->Texture1DArray.MipLevels;valid=desc->Texture1DArray.ResourceMinLODClamp==0;
                base=desc->Texture1DArray.FirstArraySlice;count=desc->Texture1DArray.ArraySize;break;
            case D3D12_SRV_DIMENSION_TEXTURE2D:kind=9;mip=desc->Texture2D.MostDetailedMip;levels=desc->Texture2D.MipLevels;valid=desc->Texture2D.ResourceMinLODClamp==0&&
                (desc->Texture2D.PlaneSlice==0||((desc->Format==(DXGI_FORMAT)22||desc->Format==(DXGI_FORMAT)47)&&desc->Texture2D.PlaneSlice==1));break;
            case D3D12_SRV_DIMENSION_TEXTURE2DARRAY:kind=13;mip=desc->Texture2DArray.MostDetailedMip;levels=desc->Texture2DArray.MipLevels;valid=desc->Texture2DArray.ResourceMinLODClamp==0&&retail_layer_range(r->desc.DepthOrArraySize,desc->Texture2DArray.FirstArraySlice,desc->Texture2DArray.ArraySize)&&
                (desc->Texture2DArray.PlaneSlice==0||((desc->Format==(DXGI_FORMAT)22||desc->Format==(DXGI_FORMAT)47)&&desc->Texture2DArray.PlaneSlice==1));base=desc->Texture2DArray.FirstArraySlice;count=desc->Texture2DArray.ArraySize;break;
            case D3D12_SRV_DIMENSION_TEXTURECUBE:kind=11;count=6;valid=retail_full_mip(desc->TextureCube.MostDetailedMip,desc->TextureCube.MipLevels,desc->TextureCube.ResourceMinLODClamp);break;
            case D3D12_SRV_DIMENSION_TEXTURECUBEARRAY:kind=16;base=desc->TextureCubeArray.First2DArrayFace;valid=retail_full_mip(desc->TextureCubeArray.MostDetailedMip,desc->TextureCubeArray.MipLevels,desc->TextureCubeArray.ResourceMinLODClamp)&&retail_cube_range(r->desc.DepthOrArraySize,base,desc->TextureCubeArray.NumCubes,&count);break;
            case D3D12_SRV_DIMENSION_TEXTURE2DMS:kind=14;valid=1;break;
            case D3D12_SRV_DIMENSION_TEXTURE2DMSARRAY:kind=15;base=desc->Texture2DMSArray.FirstArraySlice;count=desc->Texture2DMSArray.ArraySize;valid=retail_layer_range(r->desc.DepthOrArraySize,base,count);break;
            case D3D12_SRV_DIMENSION_TEXTURE3D:kind=10;valid=retail_full_mip(desc->Texture3D.MostDetailedMip,desc->Texture3D.MipLevels,desc->Texture3D.ResourceMinLODClamp);break;
            default:break;
        }
        if(levels==UINT32_MAX&&mip<r->desc.MipLevels)levels=r->desc.MipLevels-mip;
        uint32_t record[8];if(!valid||FAILED(retail_native_image_record(d,r,1,desc->Format,desc->Shader4ComponentMapping,kind,base,count,mip,levels,record)))
            reject_retail_view(18,desc->ViewDimension,desc->Format,1,0,"image-profile");
        store_retail_view(d,18,desc->ViewDimension,desc->Format,1,dst,record);return;
    }
    if(r||!desc||desc->Shader4ComponentMapping!=D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING)
        reject_retail_view(18,desc?desc->ViewDimension:0,desc?desc->Format:0,r!=NULL,0,r?"resource":!desc?"missing-desc":"component-mapping");
    write_retail_null(d,18,desc->ViewDimension,desc->Format,dst);
}
static void WINAPI retail_uav(Device *d,Resource *r,Resource *counter,const D3D12_UNORDERED_ACCESS_VIEW_DESC *desc,D3D12_CPU_DESCRIPTOR_HANDLE dst){
    if(r&&r->obj.parent==d&&r->retail_addressed&&!counter&&desc&&desc->ViewDimension==D3D12_UAV_DIMENSION_BUFFER&&desc->Buffer.CounterOffsetInBytes==0){
        const D3D12_BUFFER_UAV *v=&desc->Buffer;
        if(desc->Format==DXGI_FORMAT_UNKNOWN){
            uint32_t record[8];
            const char *reason=wh_structured_buffer_record(r->desc.Width,r->guest_va,v->FirstElement,v->NumElements,
                v->StructureByteStride,WH_STRUCTURED_STRIDE_MAX,
                r->desc.Dimension==D3D12_RESOURCE_DIMENSION_BUFFER&&
                (r->desc.Flags&D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS),v->Flags,record,retail_mapping_error);
            if(reason){reject_retail_view(19,desc->ViewDimension,desc->Format,1,0,reason);return;}
            store_retail_view(d,19,desc->ViewDimension,desc->Format,1,dst,record);
            static LONG logged;
            if(getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS")&&InterlockedIncrement(&logged)<=32)
                fprintf(stderr,"V07 STRUCTURED_UAV_VIEW stride=%u first=%llu elements=%u execution_qualified=0\n",
                    v->StructureByteStride,(unsigned long long)v->FirstElement,v->NumElements);
            return;
        }
        unsigned typed_bytes;
        if(wh_typed_buffer_format(desc->Format,&typed_bytes)){
            uint32_t record[8];
            const char *reason=wh_typed_buffer_record(r->desc.Width,r->guest_va,v->FirstElement,v->NumElements,
                desc->Format,v->StructureByteStride,r->desc.Dimension==D3D12_RESOURCE_DIMENSION_BUFFER&&
                (r->desc.Flags&D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS),v->Flags,record,retail_mapping_error);
            if(reason){reject_retail_view(19,desc->ViewDimension,desc->Format,1,0,reason);return;}
            store_retail_view(d,19,desc->ViewDimension,desc->Format,1,dst,record);
            fprintf(stderr,"V07 TYPED_BUFFER_UAV format=%u elements=%u execution_qualified=0\n",(UINT)desc->Format,v->NumElements);
            return;
        }
        retail_raw_buffer(d,19,&r->desc,r->guest_va,desc->Format,v->FirstElement,v->NumElements,v->StructureByteStride,v->Flags,dst);return;
    }
    if(r&&!counter&&r->desc.Dimension!=D3D12_RESOURCE_DIMENSION_BUFFER){
        D3D12_UNORDERED_ACCESS_VIEW_DESC inferred={0};
        if(!desc){inferred.Format=r->desc.Format;if(r->desc.Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE1D){
            if(r->desc.DepthOrArraySize==1)inferred.ViewDimension=D3D12_UAV_DIMENSION_TEXTURE1D;
            else{inferred.ViewDimension=D3D12_UAV_DIMENSION_TEXTURE1DARRAY;inferred.Texture1DArray.ArraySize=r->desc.DepthOrArraySize;}
        }else if(r->desc.Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE3D){inferred.ViewDimension=D3D12_UAV_DIMENSION_TEXTURE3D;inferred.Texture3D.WSize=r->desc.DepthOrArraySize;}else if(r->desc.DepthOrArraySize>1){inferred.ViewDimension=D3D12_UAV_DIMENSION_TEXTURE2DARRAY;inferred.Texture2DArray.ArraySize=r->desc.DepthOrArraySize;}else inferred.ViewDimension=D3D12_UAV_DIMENSION_TEXTURE2D;desc=&inferred;}
        UINT kind=0,base=0,count=r->desc.DepthOrArraySize,mip=0;int valid=0;
        switch(desc->ViewDimension){
            case D3D12_UAV_DIMENSION_TEXTURE1D:kind=8;mip=desc->Texture1D.MipSlice;valid=1;break;
            case D3D12_UAV_DIMENSION_TEXTURE1DARRAY:kind=12;mip=desc->Texture1DArray.MipSlice;base=desc->Texture1DArray.FirstArraySlice;count=desc->Texture1DArray.ArraySize;valid=1;break;
            case D3D12_UAV_DIMENSION_TEXTURE2D:kind=9;mip=desc->Texture2D.MipSlice;valid=!desc->Texture2D.PlaneSlice;break;
            case D3D12_UAV_DIMENSION_TEXTURE2DARRAY:kind=13;base=desc->Texture2DArray.FirstArraySlice;count=desc->Texture2DArray.ArraySize;mip=desc->Texture2DArray.MipSlice;valid=!desc->Texture2DArray.PlaneSlice&&retail_layer_range(r->desc.DepthOrArraySize,base,count);break;
            case D3D12_UAV_DIMENSION_TEXTURE3D:kind=10;valid=!desc->Texture3D.MipSlice&&!desc->Texture3D.FirstWSlice&&(desc->Texture3D.WSize==r->desc.DepthOrArraySize||desc->Texture3D.WSize==UINT32_MAX);break;
            default:break;
        }
        uint32_t record[8];if(!valid||FAILED(retail_native_image_record(d,r,2,desc->Format,D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,kind,base,count,mip,1,record)))reject_retail_view(19,desc->ViewDimension,desc->Format,1,0,"image-profile");
        store_retail_view(d,19,desc->ViewDimension,desc->Format,1,dst,record);return;
    }
    if(r||counter||!desc)reject_retail_view(19,desc?desc->ViewDimension:0,desc?desc->Format:0,r!=NULL,counter!=NULL,counter?"counter":r?"resource":"missing-desc");
    write_retail_null(d,19,desc->ViewDimension,desc->Format,dst);
}

/* Copy the same bytes the title can copy inline. Validate all source and
 * destination spans before publishing any writes. RTVs also own host-side
 * resource references, which follow the existing descriptor copy rules. */
static SIZE_T retail_range_count(Device *d,D3D12_DESCRIPTOR_HEAP_TYPE type,UINT nr,
                                 const D3D12_CPU_DESCRIPTOR_HANDLE *handles,const UINT *sizes){
    SIZE_T total=0;
    if(nr&&!handles)fatal("missing retail descriptor ranges");
    for(UINT i=0;i<nr;i++){
        UINT n=sizes?sizes[i]:1;
        if(!n)continue;
        if(!heap_for_span(d,type,handles[i].ptr,n)||total>SIZE_MAX/WH_DESCRIPTOR_STRIDE-n)
            fatal("invalid retail descriptor span");
        total+=n;
    }
    return total;
}
static void WINAPI retail_copy_descriptors(Device *d,UINT nd,const D3D12_CPU_DESCRIPTOR_HANDLE *dst,const UINT *ds,
    UINT ns,const D3D12_CPU_DESCRIPTOR_HANDLE *src,const UINT *ss,D3D12_DESCRIPTOR_HEAP_TYPE type){
    if((unsigned)type>=D3D12_DESCRIPTOR_HEAP_TYPE_NUM_TYPES)fatal("invalid retail descriptor type");
    if(nd>WH_DESCRIPTOR_MAX||ns>WH_DESCRIPTOR_MAX)fatal("retail descriptor range count");
    AcquireSRWLockExclusive(&d->heap_lock);
    SIZE_T count=retail_range_count(d,type,nd,dst,ds);
    if(count!=retail_range_count(d,type,ns,src,ss))fatal("retail descriptor range length mismatch");
    if((type==D3D12_DESCRIPTOR_HEAP_TYPE_RTV||type==D3D12_DESCRIPTOR_HEAP_TYPE_DSV)&&count>WH_DESCRIPTOR_MAX)
        fatal("attachment descriptor copy capacity");
    if(count&&ns==1&&nd==1)memmove((void *)dst[0].ptr,(const void *)src[0].ptr,count*WH_DESCRIPTOR_STRIDE);
    else if(count){
        BYTE *snapshot=malloc(count*WH_DESCRIPTOR_STRIDE);
        if(!snapshot)fatal("retail descriptor copy allocation");
        SIZE_T at=0;
        for(UINT i=0;i<ns;i++){
            SIZE_T bytes=(SIZE_T)(ss?ss[i]:1)*WH_DESCRIPTOR_STRIDE;
            if(bytes)memcpy(snapshot+at,(void *)src[i].ptr,bytes);
            at+=bytes;
        }
        at=0;
        for(UINT i=0;i<nd;i++){
            SIZE_T bytes=(SIZE_T)(ds?ds[i]:1)*WH_DESCRIPTOR_STRIDE;
            if(bytes)memcpy((void *)dst[i].ptr,snapshot+at,bytes);
            at+=bytes;
        }
        free(snapshot);
    }
    ReleaseSRWLockExclusive(&d->heap_lock);
    if(type==D3D12_DESCRIPTOR_HEAP_TYPE_RTV||type==D3D12_DESCRIPTOR_HEAP_TYPE_DSV)copy_descriptors(d,nd,dst,ds,ns,src,ss,type);
}
static void WINAPI retail_copy_simple(Device *d,UINT n,D3D12_CPU_DESCRIPTOR_HANDLE dst,D3D12_CPU_DESCRIPTOR_HANDLE src,
                                      D3D12_DESCRIPTOR_HEAP_TYPE type){
    retail_copy_descriptors(d,1,&dst,&n,1,&src,&n,type);
}
static HRESULT WINAPI retail_frame_interval(Device *d,void *output,UINT us,UINT period,UINT flags){
    HRESULT hr=frame_interval(&d->frames,output,us,period,flags);
    if (getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS"))
        fprintf(stderr,"WORMHOLE_NATIVE_FRAME_INTERVAL us=%u period=%u hr=%08lx\n",us,period,(unsigned long)hr);
    return hr;
}
static HRESULT WINAPI retail_frame_schedule(Device *d,UINT kind,UINT offset,const void *signals,UINT flags){
    HRESULT hr=frame_schedule(&d->frames,kind,offset,signals,flags);
    if (getenv("WORMHOLE_NATIVE_LAUNCH_DIAGNOSTICS"))
        fprintf(stderr,"WORMHOLE_NATIVE_FRAME_SCHEDULE kind=%u offset=%u flags=%u hr=%08lx\n",kind,offset,flags,(unsigned long)hr);
    return hr;
}
static HRESULT WINAPI retail_frame_wait(Device *d,UINT kind,UINT timeout,const void *objects,UINT flags,uint64_t *token){
    return frame_wait(&d->frames,kind,timeout,objects,flags,token);
}
static HRESULT WINAPI retail_present(RetailQueue *queue,UINT count,const PresentPlane *planes,const void *params){
    Queue *q=queue->core;
    AcquireSRWLockExclusive(&scheduler_lock);
    HRESULT hr=q->head?E_NOTIMPL:present_now(q,count,planes,params);
    if (hr==S_OK) frame_presented(&q->obj.parent->frames,planes->token);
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
    SLOT(dev_vt,13,native_feature_query);SLOT(dev_vt,26,custom_heap_properties);SLOT(dev_vt,38,native_copyable_footprints);
    SLOT(res_vt,8,map);SLOT(res_vt,9,unmap);SLOT(res_vt,10,resource_desc);SLOT(res_vt,11,gpu_address);SLOT(res_vt,14,heap_props);
    SLOT(alloc_vt,8,reset_allocator);SLOT(alloc_vt,9,register_allocator_callback);SLOT(list_vt,8,list_type);SLOT(list_vt,9,close_list);SLOT(list_vt,10,reset_list);SLOT(list_vt,15,copy_buffer);SLOT(list_vt,16,copy_texture);SLOT(list_vt,17,copy_resource);SLOT(list_vt,19,resolve_subresource);SLOT(list_vt,26,transition);SLOT(list_vt,52,clear_rtv);SLOT(list_vt,12,draw);SLOT(list_vt,14,dispatch_compute);SLOT(list_vt,32,bind_descriptor_heaps);SLOT(list_vt,35,bind_compute_table);SLOT(list_vt,36,bind_graphics_table);SLOT(list_vt,33,bind_compute_root);SLOT(list_vt,37,compute_constant);SLOT(list_vt,39,compute_constants);SLOT(list_vt,41,bind_cbv);SLOT(list_vt,43,bind_srv);SLOT(list_vt,45,bind_uav);SLOT(list_vt,20,topology);SLOT(list_vt,21,viewport);SLOT(list_vt,22,scissors);SLOT(list_vt,25,bind_pipeline);SLOT(list_vt,34,bind_root);SLOT(list_vt,38,graphics_constant);SLOT(list_vt,40,constants);SLOT(list_vt,50,targets);
    SLOT(queue_vt,8,update_tiles);SLOT(queue_vt,10,execute);SLOT(queue_vt,14,queue_signal);SLOT(queue_vt,15,queue_wait);SLOT(queue_vt,16,queue_timestamp_frequency);SLOT(queue_vt,17,queue_clock_calibration);SLOT(queue_vt,30,present_x);
    SLOT(fence_vt,8,completed);SLOT(fence_vt,9,on_completion);SLOT(fence_vt,10,signal_fence);SLOT(fence_vt,12,completed_address);
    SLOT(list_vt,28,begin_query);SLOT(list_vt,29,end_query);SLOT(list_vt,30,resolve_query);SLOT(list_vt,71,dword_at);SLOT(list_vt,72,timestamp_at);SLOT(list_vt,74,wait64_at);SLOT(list_vt,146,barrier146);SLOT(list_vt,139,retail_pool_reset_139);
    /* Bind only verified startup methods. Later interfaces and inline layouts
     * need separate implementations before they can return objects. */
    memcpy(retail_list6_vt,list_vt,sizeof(retail_list6_vt));
    /* Reviewed DEVICE11 signatures are identical to the already qualified
       normalized command entry points. Preserve the existing admission and
       resource ownership checks; do not create a second recording path. */
    SLOT(retail_list6_vt,11,clear_command_state);
    SLOT(retail_list6_vt,13,WhNativeInputDrawIndexed);
    SLOT(retail_list6_vt,24,WhNativeStencilRef);
    SLOT(retail_list6_vt,47,input_index);
    SLOT(retail_list6_vt,48,input_vertices);
    SLOT(retail_list6_vt,51,WhNativeClearDepth);
    SLOT(retail_list6_vt,61,execute_indirect);
    SLOT(retail_list6_vt,42,bind_graphics_cbv);
    SLOT(retail_list6_vt,44,bind_graphics_srv);
    /* Standard paired root-descriptor methods. The host still validates
       the explicit root UAV declaration and normalized input draw. */
    SLOT(retail_list6_vt,46,bind_graphics_uav);
    SLOT(retail_list6_vt,131,retail_cache_barrier);
    SLOT(retail_list6_vt,132,retail_cache_barrier);
    memcpy(retail_device_vt,retail_device_missing,sizeof(retail_device_vt));
    memcpy(retail_device_vt,dev_vt,7*sizeof(Slot));
    SLOT(retail_device_vt,8,retail_create_queue);
    SLOT(retail_device_vt,9,create_allocator);
    SLOT(retail_device_vt,13,native_feature_query);
    SLOT(retail_device_vt,14,retail_create_descriptor_heap);
    SLOT(retail_device_vt,15,retail_descriptor_increment);
    SLOT(retail_device_vt,48,retail_compute_queue);
    SLOT(retail_device_vt,16,create_root);
    SLOT(retail_device_vt,17,retail_cbv);
    SLOT(retail_device_vt,18,retail_srv);
    SLOT(retail_device_vt,19,retail_uav);
    SLOT(retail_device_vt,20,create_rtv);
    SLOT(retail_device_vt,21,create_dsv);
    SLOT(retail_device_vt,22,retail_sampler);
    SLOT(retail_device_vt,38,native_copyable_footprints);
    SLOT(retail_device_vt,23,retail_copy_descriptors);
    SLOT(retail_device_vt,24,retail_copy_simple);
    SLOT(native_query_vt,0,query);SLOT(native_query_vt,1,addref);SLOT(native_query_vt,2,release);
    SLOT(native_query_vt,3,get_private);SLOT(native_query_vt,4,set_private);SLOT(native_query_vt,5,set_interface);SLOT(native_query_vt,6,set_name);SLOT(native_query_vt,7,get_device);
    SLOT(dev_vt,39,native_create_query_heap);SLOT(retail_device_vt,39,native_create_query_heap);
    SLOT(native_command_signature_vt,0,query);SLOT(native_command_signature_vt,1,addref);SLOT(native_command_signature_vt,2,release);
    SLOT(native_command_signature_vt,3,get_private);SLOT(native_command_signature_vt,4,set_private);SLOT(native_command_signature_vt,5,set_interface);SLOT(native_command_signature_vt,6,set_name);SLOT(native_command_signature_vt,7,get_device);
    SLOT(dev_vt,41,native_create_command_signature);SLOT(retail_device_vt,41,native_create_command_signature);
    SLOT(retail_device_vt,61,retail_sampler_x);
    SLOT(dev_vt,86,native_create_pipeline_stream);SLOT(retail_device_vt,86,native_create_pipeline_stream);
    SLOT(retail_device_vt,25,retail_allocation_trace);
    SLOT(retail_device_vt,108,retail_allocation_info2);
    SLOT(retail_device_vt,26,custom_heap_properties);
    SLOT(retail_device_vt,27,retail_committed);
    SLOT(retail_device_vt,28,create_memory_heap);
    SLOT(retail_device_vt,29,create_placed);
    SLOT(retail_device_vt,30,create_reserved);
    SLOT(retail_device_vt,34,make_resident);
    SLOT(retail_device_vt,35,evict);
    SLOT(retail_device_vt,42,resource_tiling);
    SLOT(retail_device_vt,44,retail_place_state);
    SLOT(retail_device_vt,57,retail_deserialize_graphics_x);
    SLOT(retail_device_vt,60,retail_graphics_slot60);
    SLOT(retail_device_vt,62,retail_create_compute_pipeline_x);
    SLOT(retail_device_vt,67,retail_deserialize_pipeline_x);
    SLOT(retail_device_vt,70,retail_address_srv);
    SLOT(retail_device_vt,74,retail_register_pages);
    SLOT(retail_device_vt,75,unregister_pages);
    SLOT(retail_device_vt,127,retail_committed_layout);
    SLOT(retail_device_vt,133,retail_place_layout);
    SLOT(retail_device_vt,36,create_fence);
    SLOT(retail_device_vt,73,create_list);
    SLOT(retail_device_vt,78,retail_frame_interval);
    SLOT(retail_device_vt,79,retail_frame_schedule);
    SLOT(retail_device_vt,80,retail_frame_wait);
    memcpy(retail_queue_vt,retail_queue_missing,sizeof(retail_queue_vt));
    SLOT(retail_queue_vt,0,retail_queue_query);
    SLOT(retail_queue_vt,1,retail_queue_addref);
    SLOT(retail_queue_vt,2,retail_queue_release);
    SLOT(retail_queue_vt,7,retail_queue_device);
    SLOT(retail_queue_vt,8,retail_update_tiles);
    SLOT(retail_queue_vt,10,retail_execute);
    SLOT(retail_queue_vt,16,retail_queue_signal);
    SLOT(retail_queue_vt,17,retail_queue_wait);
    SLOT(retail_queue_vt,18,retail_queue_timestamp_frequency);
    SLOT(retail_queue_vt,19,retail_queue_clock_calibration);
    SLOT(retail_queue_vt,25,retail_queue_signal_x);
    SLOT(retail_queue_vt,31,retail_copy_page_mappings);
    SLOT(retail_queue_vt,32,retail_present);
    SLOT(retail_queue_vt,35,retail_execute_frame);
    return TRUE;
}
static int retail_profile(const void *params){
    /* 0x20004 has 18 DWORDs. Never read a full record for an unknown SDK. */
    uint32_t version,words[18];
    memcpy(&version,params,sizeof(version));
    if (version!=0x20004) return 0;
    memcpy(words,params,sizeof(words));
    if (words[8]>1 || words[9]>1) return 0;
    words[8]=words[9]=0;
    static const uint32_t expected[18]={[0]=0x20004,[2]=0x100000,[10]=1,[15]=0x20};
    return memcmp(words,expected,sizeof(words))==0;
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
        "WORMHOLE_NATIVE_SPARSE_BUFFERS","WORMHOLE_NATIVE_SPARSE_IMAGES","WORMHOLE_NATIVE_SPARSE_IMAGE_POOLS",
        "WORMHOLE_NATIVE_SPARSE_IMAGE_CONTROL","WORMHOLE_NATIVE_XBOX_SPARSE","WORMHOLE_NATIVE_RESIDENCY",
        "WORMHOLE_NATIVE_ASYNC_COPY","WORMHOLE_NATIVE_ASYNC_COMPUTE","WORMHOLE_NATIVE_ASYNC_ORDERED",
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
    if (!out) return E_POINTER;
    int retail=equal(iid,&xbox_device11);
    HRESULT hr=check_output(iid,retail?&xbox_device11:&IID_ID3D12Device,out);
    if(FAILED(hr))return hr;
    if(!params)return E_INVALIDARG;
    if(adapter||!(retail?retail_profile(params):supported_profile(params))||!mvp_profile_ok())return E_NOTIMPL;
    if(!InitOnceExecuteOnce(&tables_once,init_tables,NULL,NULL))return E_FAIL;
    if(!wh_clzero_install())return E_FAIL;
    if(retail&&!wh_clzero_cpu_supported())fputs("V07 CPU_CLZERO_COMPAT installed\n",stderr);
    Device *d=calloc(1,sizeof(*d));if(!d)return E_OUTOFMEMORY;
    if(!wh_rpc_connect(&d->rpc)){free(d);return E_FAIL;}
    uint8_t features[4]={0};const char *graphics=getenv("WORMHOLE_NATIVE_GRAPHICS");if(graphics&&strcmp(graphics,"1")==0)features[0]=2;const char *input=getenv("WORMHOLE_NATIVE_INPUT_ASSEMBLY");d->input_assembly=(features[0]&2)&&input&&!strcmp(input,"1");if(d->input_assembly)features[0]|=32;const char *compute=getenv("WORMHOLE_NATIVE_COMPUTE");d->compute_enabled=compute&&strcmp(compute,"1")==0;if(d->compute_enabled)features[0]|=16;const char *inline_roots=getenv("WORMHOLE_NATIVE_INLINE_ROOTS");d->inline_roots=d->compute_enabled&&inline_roots&&strcmp(inline_roots,"1")==0;d->next_va=UINT64_C(0x100000000);const char *sparse=getenv("WORMHOLE_NATIVE_XBOX_SPARSE");d->sparse_guest=sparse&&strcmp(sparse,"1")==0;const char *sparse_textures=getenv("WORMHOLE_NATIVE_XBOX_SPARSE_TEXTURES");d->sparse_textures=sparse_textures&&!strcmp(sparse_textures,"1");const char *residency=getenv("WORMHOLE_NATIVE_RESIDENCY");d->residency_enabled=!d->compute_enabled&&residency&&strcmp(residency,"1")==0;const char *textures=getenv("WORMHOLE_NATIVE_TEXTURE_HEAPS");d->texture_heaps=textures&&strcmp(textures,"1")==0;hr=status(wh_rpc_call(&d->rpc,1,features,4,NULL,0));
    if(FAILED(hr)){wh_rpc_disconnect(&d->rpc);free(d);return hr;}
    if (retail) {
        d->use_descriptor_api=1;
        hr=status(wh_rpc_call(&d->rpc,5,NULL,0,NULL,0));
        if (FAILED(hr)) {
            wh_rpc_call(&d->rpc,2,NULL,0,NULL,0);
            wh_rpc_disconnect(&d->rpc);
            free(d);
            return hr;
        }
        fputs("WORMHOLE_NATIVE_RETAIL_DEVICE Vulkan session created\n",stderr);
    }
    init_obj(&d->obj,retail?retail_device_vt:dev_vt,DEV,NULL);d->next_descriptor=0x10000;const char *descriptor_heaps=getenv("WORMHOLE_NATIVE_DESCRIPTOR_HEAPS");d->descriptor_heaps=descriptor_heaps&&strcmp(descriptor_heaps,"1")==0;const char *tables=getenv("WORMHOLE_NATIVE_BUFFER_TABLES");d->buffer_tables=d->descriptor_heaps&&d->inline_roots&&tables&&strcmp(tables,"1")==0;const char *async=getenv("WORMHOLE_NATIVE_ASYNC_COPY");d->async_copy=async&&strcmp(async,"1")==0;const char *async_compute=getenv("WORMHOLE_NATIVE_ASYNC_COMPUTE");d->async_compute=d->compute_enabled&&async_compute&&strcmp(async_compute,"1")==0;const char *async_ordered=getenv("WORMHOLE_NATIVE_ASYNC_ORDERED");d->async_ordered=async_ordered&&strcmp(async_ordered,"1")==0;const char *writeback=getenv("WORMHOLE_NATIVE_XMEM_WRITEBACK");d->xmem_writeback=writeback&&strcmp(writeback,"1")==0;const char *access=getenv("WORMHOLE_NATIVE_XMEM_ACCESS");d->xmem_access=access&&strcmp(access,"1")==0;vm_device_created();*out=d;return S_OK;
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

/* Private bridge for the separately versioned native BVH builder DLL.
 * No foreign Vulkan pointers or handles cross the guest boundary. */
HRESULT WINAPI WhNativeBvhPrebuild(Device *d,UINT count,uint64_t stride,UINT flags,UINT opaque,uint64_t *sizes){
    if(!sizes)return E_POINTER;
    sizes[0]=sizes[1]=0;
    if(!d||d->obj.kind!=DEV||opaque>1)return E_INVALIDARG;
    uint8_t b[20],r[16];wh_put32(b,count);wh_put64(b+4,stride);wh_put32(b+12,flags);wh_put32(b+16,opaque);
    HRESULT hr=status(wh_rpc_call(&d->rpc,64,b,sizeof(b),r,sizeof(r)));
    if(SUCCEEDED(hr)){sizes[0]=wh_get64(r);sizes[1]=wh_get64(r+8);if(!sizes[0]||!sizes[1])return E_FAIL;}
    return hr;
}
