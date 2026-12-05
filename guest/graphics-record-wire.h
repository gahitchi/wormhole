/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_GRAPHICS_RECORD_WIRE_H
#define WH_GRAPHICS_RECORD_WIRE_H
#include "native-input-wire.h"
#define WH_GRAPHICS_RECORD_CAPTURE_RPC 116u
#define WH_GRAPHICS_RECORD_RELEASE_RPC 117u
#define WH_GRAPHICS_RECORD_PLAN_RPC 118u
#define WH_GRAPHICS_RECORD_PLAN_BYTES 264u
#define WH_GRAPHICS_RECORD_MAX (32u+3u*1024u*1024u+12u+32u*40u+4096u*32u)
typedef struct{uint32_t parameter,descriptor,words[8];} WhGraphicsRecord;
typedef struct{uint64_t guest_base,resource,resource_offset,bytes;} WhGraphicsGuestBuffer;
typedef struct{uint32_t parameter,count,descriptor[32],flags[32];} WhGraphicsRecordPlan;
static inline uint32_t wh_gr_u32(const uint8_t *p){
    return (uint32_t)p[0]|((uint32_t)p[1]<<8)|((uint32_t)p[2]<<16)|((uint32_t)p[3]<<24);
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
        if((flags&~1u)||(i&&slot<=p.descriptor[i-1]))return 0;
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
        if(p->descriptor[i]>=heap_bytes/32-first||(p->flags[i]&~1u)||
           (i&&p->descriptor[i]<=p->descriptor[i-1]))return 0;
    for(uint32_t i=0;i<p->count;i++){
        out[i].parameter=p->parameter;out[i].descriptor=p->descriptor[i];
        const uint8_t *record=heap+32*(first+p->descriptor[i]);
        for(unsigned j=0;j<8;j++)out[i].words[j]=wh_gr_u32(record+4*j);
    }
    return p->count;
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
