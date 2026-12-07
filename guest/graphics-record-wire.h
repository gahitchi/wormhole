/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_GRAPHICS_RECORD_WIRE_H
#define WH_GRAPHICS_RECORD_WIRE_H
#include "native-input-wire.h"
#define WH_GRAPHICS_RECORD_CAPTURE_RPC 116u
#define WH_GRAPHICS_RECORD_RELEASE_RPC 117u
#define WH_GRAPHICS_RECORD_PLAN_RPC 118u
#define WH_GRAPHICS_SAMPLER_CAPTURE_RPC 119u
#define WH_GRAPHICS_RAW_PLAN_RPC 120u
#define WH_GRAPHICS_RAW_CAPTURE_RPC 121u
#define WH_GRAPHICS_SAMPLER_MAX (16u+2048u*16u)
#define WH_GRAPHICS_RECORD_PLAN_BYTES 264u
#define WH_GRAPHICS_RECORD_CBV 0x100u
#define WH_GRAPHICS_RECORD_FLAGS 0x101u
#define WH_GRAPHICS_RECORD_MAX (32u+3u*1024u*1024u+12u+32u*40u+4096u*32u)
/* The evidence-file budget is not an admission criterion. In observation
 * mode, the exact host plan is still required for every diagnostic PSO. */
static inline int wh_graphics_capture_route(int ordinary,int eligible,int captured,int observe){
    return !ordinary&&eligible&&(captured||observe);
}
/* Only a recoverable ordinary argument rejection may trigger a split
 * probe. Backend failures, allocation failures and disabled profiles
 * must retain their original semantics. */
static inline int wh_graphics_split_recovery(int argument_reject,int normalized,int observe,int execute,int root_supported){
    return argument_reject&&normalized&&observe&&execute&&root_supported;
}
/* DSV declaration and depth/stencil enable are independent. Retain the
 * declaration for guest binding validation, but omit a disabled depth
 * attachment from the normalized native draw. Preserve the old narrow
 * no-input D32S8 route for existing controls. */
static inline int wh_graphics_normalized_profile(int retail,int input,int active,
    uint32_t declared_dsv,uint32_t elements,int mrt,int capture_only){
    return retail&&input&&(active||!declared_dsv||elements||mrt||capture_only||declared_dsv!=20);
}
static inline uint32_t wh_graphics_native_dsv(uint32_t declared_dsv,int active,int normalized){
    return normalized&&!active?0:declared_dsv;
}
static inline int wh_graphics_depth_binding(int active,int normalized,uint32_t declared,
    int bound,uint32_t actual,int valid){
    if(active)return bound&&valid&&actual==declared;
    if(!bound)return 1;
    return normalized&&declared&&valid&&actual==declared;
}
typedef struct{uint32_t parameter,descriptor,words[8];} WhGraphicsRecord;
typedef struct{uint64_t guest_base,resource,resource_offset,bytes;} WhGraphicsGuestBuffer;
typedef struct{uint32_t parameter,count,descriptor[32],flags[32];} WhGraphicsRecordPlan;
static inline uint32_t wh_gr_u32(const uint8_t *p){
    return (uint32_t)p[0]|((uint32_t)p[1]<<8)|((uint32_t)p[2]<<16)|((uint32_t)p[3]<<24);
}
/* Convert the full 32-byte-stride guest sampler heap into a tight
 * 16-byte-stride snapshot. Never compact slots or silently fill holes.
 * Host independently validates each physical sampler before allocating. */
static inline size_t wh_graphics_sampler_wire(const uint8_t *heap,size_t bytes,uint8_t *out,size_t cap){
    if(!heap||!out||!bytes||bytes%32||bytes/32>2048)return 0;
    size_t count=bytes/32,n=16+count*16;if(n>cap)return 0;
    for(size_t i=0;i<count;i++)for(size_t j=16;j<32;j++)if(heap[32*i+j])return 0;
    memset(out,0,16);memcpy(out,"WHGSS1\0\0",8);wh_ia_u32(out+8,(uint32_t)count);
    for(size_t i=0;i<count;i++)memcpy(out+16+16*i,heap+32*i,16);
    return n;
}
/* Plan request uses the exact original pair envelope; no heap coordinates
 * or offsets are supplied by the guest. */
static inline size_t wh_graphics_record_plan_request(const uint8_t *root,size_t nr,
    const uint8_t *vs,size_t nv,const uint8_t *ps,size_t np,uint8_t *out,size_t cap){
    if(!root||!vs||!ps||!out||!nr||!nv||!np||nr>1024u*1024u||nv>1024u*1024u||np>1024u*1024u)return 0;
    size_t n=12+nr+nv+np;if(n>cap)return 0;
    wh_ia_u32(out,(uint32_t)nr);wh_ia_u32(out+4,(uint32_t)nv);wh_ia_u32(out+8,(uint32_t)np);
    memcpy(out+12,root,nr);memcpy(out+12+nr,vs,nv);memcpy(out+12+nr+nv,ps,np);return n;
}
static inline int wh_graphics_record_plan_decode(const uint8_t *wire,size_t n,WhGraphicsRecordPlan *out){
    if(!wire||!out||n!=WH_GRAPHICS_RECORD_PLAN_BYTES)return 0;
    WhGraphicsRecordPlan p={0};p.parameter=wh_gr_u32(wire);p.count=wh_gr_u32(wire+4);
    if(p.parameter>=32||!p.count||p.count>32)return 0;
    for(uint32_t i=0;i<32;i++){
        uint32_t slot=wh_gr_u32(wire+8+8*i),flags=wh_gr_u32(wire+12+8*i);
        if(i>=p.count){if(slot||flags)return 0;continue;}
        if((flags&~WH_GRAPHICS_RECORD_FLAGS)||(i&&slot<=p.descriptor[i-1]))return 0;
        p.descriptor[i]=slot;p.flags[i]=flags;
    }
    *out=p;return 1;
}
/* Caller holds a live heap reference and descriptor synchronization.
 * first is the bound table's index into the 32-byte raw heap.
 * Validate the entire plan before reading or publishing any records. */
static inline size_t wh_graphics_record_collect(const WhGraphicsRecordPlan *p,
    const uint8_t *heap,size_t heap_bytes,size_t first,WhGraphicsRecord *out,size_t capacity){
    if(!p||!heap||!out||p->parameter>=32||!p->count||p->count>32||p->count>capacity||
       heap_bytes%32||first>=heap_bytes/32)return 0;
    for(uint32_t i=0;i<p->count;i++)
        if(p->descriptor[i]>=heap_bytes/32-first||(p->flags[i]&~WH_GRAPHICS_RECORD_FLAGS)||
           (i&&p->descriptor[i]<=p->descriptor[i-1]))return 0;
    for(uint32_t i=0;i<p->count;i++){
        out[i].parameter=p->parameter;out[i].descriptor=p->descriptor[i];
        const uint8_t *record=heap+32*(first+p->descriptor[i]);
        for(unsigned j=0;j<8;j++)out[i].words[j]=wh_gr_u32(record+4*j);
    }
    return p->count;
}
/* Mirrors the host's reviewed PhysicalCbv decoder. Only class-marked
 * records may enter this path; image identities are never interpreted as VAs. */
static inline int wh_graphics_record_cbv(const WhGraphicsRecord *r,uint64_t *address,uint64_t *bytes){
    if(!r||!address||!bytes)return 0;
    const uint32_t *w=r->words;
    uint64_t a=(uint64_t)w[0]|((uint64_t)(w[1]&0xffffu)<<32);
    if(w[1]>>16!=16||w[3]!=(0xfacu|(77u<<12)|(1u<<24)|(1u<<28))||
        w[4]||w[5]||w[6]||w[7]||!a||(a&3)||!w[2]||w[2]>4096)return 0;
    uint64_t n=(uint64_t)w[2]*16;
    if(n>(UINT64_C(1)<<48)-a)return 0;
    *address=a;*bytes=n;return 1;
}
typedef struct {size_t count;WhGraphicsGuestBuffer ranges[32];void *owners[32];} WhGraphicsRecordRanges;
typedef void *(*WhGraphicsRangeRetain)(void *,uint64_t,uint64_t,WhGraphicsGuestBuffer *);
typedef void (*WhGraphicsRangeRelease)(void *,void *);
static inline void wh_graphics_record_ranges_release(WhGraphicsRecordRanges *r,void *ctx,WhGraphicsRangeRelease release){
    while(r->count){size_t i=--r->count;release(ctx,r->owners[i]);r->owners[i]=NULL;memset(&r->ranges[i],0,sizeof(r->ranges[i]));}
}
/* Retain only the allocations referenced by the exact CBV intervals.
 * A callback returns one retained allocation and its authoritative range.
 * Deduplicate identical owners, reject overlaps, unwind on every failure. */
static inline int wh_graphics_record_ranges(const WhGraphicsRecordPlan *p,const WhGraphicsRecord *records,
    void *ctx,WhGraphicsRangeRetain retain,WhGraphicsRangeRelease release,WhGraphicsRecordRanges *out){
    if(!p||!records||!retain||!release||!out||out->count||!p->count||p->count>32||p->parameter>=32)return 0;
    WhGraphicsRecordRanges pending={0};
    for(size_t i=0;i<p->count;i++){
        if(records[i].parameter!=p->parameter||records[i].descriptor!=p->descriptor[i]||
            (p->flags[i]&~WH_GRAPHICS_RECORD_FLAGS)||(i&&p->descriptor[i]<=p->descriptor[i-1]))goto fail;
        if(!(p->flags[i]&WH_GRAPHICS_RECORD_CBV))continue;
        uint64_t address,bytes;
        if(!wh_graphics_record_cbv(&records[i],&address,&bytes))goto fail;
        WhGraphicsGuestBuffer b={0};void *owner=retain(ctx,address,bytes,&b);
        if(!owner)goto fail;
        int valid=b.guest_base&&!(b.guest_base&3)&&b.resource&&b.bytes&&
            b.guest_base<(UINT64_C(1)<<48)&&b.bytes<=(UINT64_C(1)<<48)-b.guest_base&&
            b.resource_offset<=UINT64_MAX-b.bytes&&address>=b.guest_base&&
            address-b.guest_base<=b.bytes&&bytes<=b.bytes-(address-b.guest_base);
        int duplicate=0;
        if(valid)for(size_t j=0;j<pending.count;j++){
            const WhGraphicsGuestBuffer *q=&pending.ranges[j];
            if(pending.owners[j]==owner){
                duplicate=1;
                if(q->guest_base!=b.guest_base||q->resource!=b.resource||q->resource_offset!=b.resource_offset||q->bytes!=b.bytes)valid=0;
            }else if(b.guest_base<q->guest_base+q->bytes&&q->guest_base<b.guest_base+b.bytes)valid=0;
        }
        if(!valid||duplicate){release(ctx,owner);if(!valid)goto fail;continue;}
        pending.ranges[pending.count]=b;pending.owners[pending.count++]=owner;
    }
    *out=pending;return 1;
fail:
    wh_graphics_record_ranges_release(&pending,ctx,release);return 0;
}
/* Inputs must be retained immutable copies from the provider's execution
 * snapshot. No caller-supplied physical table offsets are serialized.
 * The native host independently reconciles the complete original pair. */
static inline size_t wh_graphics_record_wire(uint32_t parameter,const uint8_t *root,size_t nr,
    const uint8_t *vs,size_t nv,const uint8_t *ps,size_t np,
    const WhGraphicsRecord *records,size_t count,const WhGraphicsGuestBuffer *buffers,size_t ranges,
    uint8_t *out,size_t cap){
    if(parameter>=32||!root||!vs||!ps||!nr||!nv||!np||nr>1024u*1024u||nv>1024u*1024u||np>1024u*1024u||
        !records||!count||count>32||ranges>4096||(ranges&&!buffers)||!out)return 0;
    size_t pair=12+nr+nv+np,n=32+pair+40*count+32*ranges;
    if(n>cap||n>WH_GRAPHICS_RECORD_MAX)return 0;
    for(size_t i=0;i<count;i++){
        if(records[i].parameter!=parameter)return 0;
        for(size_t j=0;j<i;j++)if(records[i].descriptor==records[j].descriptor)return 0;
    }
    for(size_t i=0;i<ranges;i++){
        const WhGraphicsGuestBuffer *b=&buffers[i];
        if(!b->guest_base||(b->guest_base&3)||!b->resource||!b->bytes||b->guest_base>=(UINT64_C(1)<<48)||
            b->bytes>(UINT64_C(1)<<48)-b->guest_base||b->resource_offset>UINT64_MAX-b->bytes)return 0;
    }
    memset(out,0,32);memcpy(out,"WHGRS1\0\0",8);
    wh_ia_u32(out+8,parameter);wh_ia_u32(out+12,(uint32_t)pair);
    wh_ia_u32(out+16,(uint32_t)count);wh_ia_u32(out+20,(uint32_t)ranges);
    wh_ia_u32(out+32,(uint32_t)nr);wh_ia_u32(out+36,(uint32_t)nv);wh_ia_u32(out+40,(uint32_t)np);
    size_t at=44;memcpy(out+at,root,nr);at+=nr;memcpy(out+at,vs,nv);at+=nv;memcpy(out+at,ps,np);at+=np;
    for(size_t i=0;i<count;i++,at+=40){
        wh_ia_u32(out+at,records[i].parameter);wh_ia_u32(out+at+4,records[i].descriptor);
        for(unsigned j=0;j<8;j++)wh_ia_u32(out+at+8+4*j,records[i].words[j]);
    }
    for(size_t i=0;i<ranges;i++,at+=32){
        wh_ia_u64(out+at,buffers[i].guest_base);wh_ia_u64(out+at+8,buffers[i].resource);
        wh_ia_u64(out+at+16,buffers[i].resource_offset);wh_ia_u64(out+at+24,buffers[i].bytes);
    }
    return at;
}
#endif
