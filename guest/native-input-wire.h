/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_NATIVE_INPUT_WIRE_H
#define WH_NATIVE_INPUT_WIRE_H
#include <stdint.h>
#include <stddef.h>
#include <string.h>

/* Normalized guest-side ownership and serialization. Xbox vtable/VA
 * resolution belongs to the provider, not to this endian-stable contract.
 * Names must already have been copied into guest-owned storage. */
#define WH_INPUT_SLOTS 32u
#define WH_INPUT_NAME 64u
#define WH_INPUT_SPEC_MAX (12u+12u*32u+84u*32u)
#define WH_INPUT_DRAW_MAX (72u+32u*32u+24u*32u)
#define WH_INPUT_PIPELINE_RPC 102u
#define WH_INPUT_DRAW_RPC 101u
typedef struct {
    uint32_t index,slot,offset,format,rate,step;
    char name[WH_INPUT_NAME];
} WhInputElement;
typedef struct { uint32_t count; WhInputElement elements[WH_INPUT_SLOTS]; } WhInputLayout;
typedef struct { uint32_t slot; uint64_t resource,offset,bytes; } WhInputView;
typedef struct { uint32_t parameter; uint64_t resource,offset; } WhInputRoot;
typedef struct { uint32_t format; uint64_t resource,offset,bytes; } WhInputIndex;
typedef struct {
    uint64_t image,pipeline;
    uint32_t count,instances,first;
    int32_t base_vertex;
    uint32_t first_instance;
    WhInputIndex index;
    uint32_t view_count,root_count;
    WhInputView views[WH_INPUT_SLOTS];
    WhInputRoot roots[WH_INPUT_SLOTS];
} WhInputDraw;
static inline void wh_ia_u32(uint8_t *p,uint32_t v){
    for(unsigned i=0;i<4;i++)p[i]=(uint8_t)(v>>(i*8));
}
static inline void wh_ia_u64(uint8_t *p,uint64_t v){
    for(unsigned i=0;i<8;i++)p[i]=(uint8_t)(v>>(i*8));
}
static inline unsigned wh_ia_name_length(const char name[WH_INPUT_NAME]){
    unsigned n=0;
    for(;n<WH_INPUT_NAME&&name[n];n++){
        unsigned ch=(unsigned char)name[n];
        if(!((ch>='A'&&ch<='Z')||(ch>='a'&&ch<='z')||ch=='_'||(n&&ch>='0'&&ch<='9')))return 0;
    }
    if(!n||n==WH_INPUT_NAME)return 0;
    for(unsigned i=n;i<WH_INPUT_NAME;i++)if(name[i])return 0;
    if(n>=3&&(name[0]=='s'||name[0]=='S')&&(name[1]=='v'||name[1]=='V')&&name[2]=='_')return 0;
    return n;
}
static inline unsigned wh_ia_upper(unsigned c){return c>='a'&&c<='z'?c-'a'+'A':c;}
static inline int wh_ia_equal(const char *a,const char *b){
    for(unsigned i=0;i<WH_INPUT_NAME;i++){
        if(wh_ia_upper((unsigned char)a[i])!=wh_ia_upper((unsigned char)b[i]))return 0;
        if(!a[i])return 1;
    }
    return 0;
}
/* Append sentinel is preserved for the host's typed alignment calculation.
 * Per-instance divisor 1 is supported, never substitute another divisor.
 * Do not change the layout when an invalid element is rejected. */
static inline int wh_ia_add_element(WhInputLayout *layout,const WhInputElement *e){
    if(!layout||!e||layout->count>=WH_INPUT_SLOTS||e->slot>=WH_INPUT_SLOTS||
       !e->format||e->rate>1||e->step!=e->rate||!wh_ia_name_length(e->name))return 0;
    for(unsigned i=0;i<layout->count;i++){
        const WhInputElement *old=&layout->elements[i];
        if((old->slot==e->slot&&old->rate!=e->rate)||
           (old->index==e->index&&wh_ia_equal(old->name,e->name)))return 0;
    }
    layout->elements[layout->count++]=*e;return 1;
}
/* Strides are supplied by bound vertex views, not guessed from PSO
 * element sizes. Canonical slot order, original attribute order.
 * Validation happens before any caller-visible packet write. */
static inline size_t wh_ia_spec(const WhInputLayout *layout,uint32_t topology,
    const uint32_t strides[WH_INPUT_SLOTS],uint32_t bound_mask,uint8_t *out,size_t cap){
    if(!layout||!strides||!out||!layout->count||layout->count>WH_INPUT_SLOTS||topology<1||topology>5)return 0;
    uint32_t used=0,rate[WH_INPUT_SLOTS]={0};unsigned nb=0;
    WhInputLayout check={0};
    for(unsigned i=0;i<layout->count;i++){
        const WhInputElement *e=&layout->elements[i];
        if(!wh_ia_add_element(&check,e))return 0;
        uint32_t bit=UINT32_C(1)<<e->slot;
        if(!(bound_mask&bit))return 0;
        if(!(used&bit)){used|=bit;nb++;rate[e->slot]=e->rate;}
    }
    size_t bytes=12u+12u*nb+84u*layout->count;if(cap<bytes)return 0;
    memset(out,0,bytes);wh_ia_u32(out,topology);wh_ia_u32(out+4,nb);wh_ia_u32(out+8,layout->count);
    size_t at=12;
    for(unsigned slot=0;slot<WH_INPUT_SLOTS;slot++)if(used&(UINT32_C(1)<<slot)){
        wh_ia_u32(out+at,slot);wh_ia_u32(out+at+4,strides[slot]);wh_ia_u32(out+at+8,rate[slot]);at+=12;
    }
    for(unsigned i=0;i<layout->count;i++){
        const WhInputElement *e=&layout->elements[i];
        wh_ia_u32(out+at,e->index);wh_ia_u32(out+at+4,e->slot);wh_ia_u32(out+at+8,e->offset);
        wh_ia_u32(out+at+12,e->format);wh_ia_u32(out+at+16,wh_ia_name_length(e->name));
        memcpy(out+at+20,e->name,WH_INPUT_NAME);at+=84;
    }
    return at;
}
/* Resource IDs must be resolved from retained guest references. Packet
 * validation here is independent of the host's physical resource checks. */
/* Observation-only records can be structurally validated without a
 * pipeline ID. Only the executable serializer below may emit draw bytes. */
static inline int wh_ia_draw_valid(const WhInputDraw *d,int allow_empty,int executable){
    if(!d||!d->image||(executable?!d->pipeline:d->pipeline!=0)||!d->count||!d->instances||
       (uint64_t)d->count*d->instances>1048576||d->first>UINT32_MAX-(d->count-1)||d->first_instance>UINT32_MAX-(d->instances-1)||
       (!allow_empty&&!d->view_count)||d->view_count>32||d->root_count>32)return 0;
    const WhInputIndex *idx=&d->index;
    if(!idx->format){
        if(idx->resource||idx->offset||idx->bytes||d->base_vertex)return 0;
    }else{
        uint64_t width=idx->format==42?4:idx->format==57?2:0;
        if(!width||!idx->resource||!idx->bytes||idx->offset%width||idx->bytes%width||
           idx->offset>UINT64_MAX-idx->bytes||((uint64_t)d->first+d->count)*width>idx->bytes)return 0;
    }
    uint32_t used=0,roots=0;
    for(unsigned i=0;i<d->view_count;i++){
        const WhInputView *v=&d->views[i];
        if(v->slot>=32||!v->resource||!v->bytes||v->offset>UINT64_MAX-v->bytes||(used&(UINT32_C(1)<<v->slot)))return 0;
        used|=UINT32_C(1)<<v->slot;
    }
    for(unsigned i=0;i<d->root_count;i++){
        const WhInputRoot *r=&d->roots[i];
        if(r->parameter>=32||!r->resource||(roots&(UINT32_C(1)<<r->parameter)))return 0;
        roots|=UINT32_C(1)<<r->parameter;
    }
    return 1;
}
static inline size_t wh_ia_draw_wire(const WhInputDraw *d,uint8_t *out,size_t cap,int allow_empty,int executable){
    if(!out||!wh_ia_draw_valid(d,allow_empty,executable))return 0;
    const WhInputIndex *idx=&d->index;
    size_t bytes=72u+32u*d->view_count+24u*d->root_count;if(cap<bytes)return 0;
    memset(out,0,bytes);wh_ia_u64(out,d->image);wh_ia_u64(out+8,d->pipeline);
    wh_ia_u32(out+16,d->count);wh_ia_u32(out+20,d->instances);wh_ia_u32(out+24,d->first);wh_ia_u32(out+28,(uint32_t)d->base_vertex);
    wh_ia_u32(out+32,d->view_count);wh_ia_u32(out+36,d->root_count);wh_ia_u32(out+40,idx->format);wh_ia_u32(out+44,d->first_instance);
    wh_ia_u64(out+48,idx->resource);wh_ia_u64(out+56,idx->offset);wh_ia_u64(out+64,idx->bytes);
    size_t at=72;
    for(unsigned i=0;i<d->view_count;i++){
        const WhInputView *v=&d->views[i];wh_ia_u32(out+at,v->slot);wh_ia_u64(out+at+8,v->resource);
        wh_ia_u64(out+at+16,v->offset);wh_ia_u64(out+at+24,v->bytes);at+=32;
    }
    for(unsigned i=0;i<d->root_count;i++){
        const WhInputRoot *r=&d->roots[i];wh_ia_u32(out+at,r->parameter);
        wh_ia_u64(out+at+8,r->resource);wh_ia_u64(out+at+16,r->offset);at+=24;
    }
    return at;
}
static inline size_t wh_ia_draw_profile(const WhInputDraw *d,uint8_t *out,size_t cap,int allow_empty){
    return wh_ia_draw_wire(d,out,cap,allow_empty,1);
}
static inline size_t wh_ia_draw_observation(const WhInputDraw *d,uint8_t *out,size_t cap){
    return wh_ia_draw_wire(d,out,cap,1,0);
}
static inline size_t wh_ia_draw(const WhInputDraw *d,uint8_t *out,size_t cap){return wh_ia_draw_profile(d,out,cap,0);}
#endif
