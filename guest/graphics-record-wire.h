/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_GRAPHICS_RECORD_WIRE_H
#define WH_GRAPHICS_RECORD_WIRE_H
#include "native-input-wire.h"
#define WH_GRAPHICS_RECORD_CAPTURE_RPC 116u
#define WH_GRAPHICS_RECORD_RELEASE_RPC 117u
#define WH_GRAPHICS_RECORD_MAX (32u+3u*1024u*1024u+12u+32u*40u+4096u*32u)
typedef struct{uint32_t parameter,descriptor,words[8];} WhGraphicsRecord;
typedef struct{uint64_t guest_base,resource,resource_offset,bytes;} WhGraphicsGuestBuffer;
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
