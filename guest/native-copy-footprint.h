/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_NATIVE_COPY_FOOTPRINT_H
#define WH_NATIVE_COPY_FOOTPRINT_H
#include <stdint.h>
/* Adapter-independent, single-plane copy metadata. A footprint is not
 * permission to create or execute a resource with these parameters. */
#define WH_FOOTPRINT_MAX_SUBRESOURCES 30720u
struct wh_footprint_desc {
    uint64_t width,alignment;
    uint32_t dimension,height,depth_array,mips,format,samples,quality,layout;
};
struct wh_footprint {
    uint64_t offset,row_bytes;
    uint32_t format,width,height,depth,pitch,rows;
};
struct wh_footprint_plan {
    struct wh_footprint_desc desc;
    uint32_t mips,block,bytes,count;
};
static inline int wh_fp_add(uint64_t a,uint64_t b,uint64_t *out){
    if(a>UINT64_MAX-b)return 0;
    *out=a+b;return 1;
}
static inline int wh_fp_mul(uint64_t a,uint64_t b,uint64_t *out){
    if(b&&a>UINT64_MAX/b)return 0;
    *out=a*b;return 1;
}
static inline int wh_fp_align(uint64_t a,uint64_t align,uint64_t *out){
    uint64_t padding=(align-a%align)%align;
    return wh_fp_add(a,padding,out);
}
static inline int wh_fp_format(uint32_t f,uint32_t *block,uint32_t *bytes){
    *block=1;
    switch(f){
#define WH_FORMAT(dxgi,vk,nbytes,gfx,channels,execution,xg,general,clear,storage) case dxgi:*bytes=nbytes;return 1;
#include "retail-formats.def"
#undef WH_FORMAT
    /* Single-plane typeless families and typed variants with known byte
     * geometry. Packed depth/stencil and video planes are not admitted. */
    case 1:*bytes=16;return 1;
    case 9:case 15:*bytes=8;return 1;
    case 23:case 27:case 33:case 39:case 90:case 92:case 93:*bytes=4;return 1;
    case 48:case 53:*bytes=2;return 1;
    case 60:*bytes=1;return 1;
    case 70:case 71:case 72:case 79:case 80:case 81:*block=4;*bytes=8;return 1;
    case 73:case 74:case 75:case 76:case 77:case 78:case 82:case 83:case 84:
    case 94:case 95:case 96:case 97:case 98:case 99:*block=4;*bytes=16;return 1;
    default:return 0;
    }
}
static inline int wh_fp_plan(const struct wh_footprint_desc *d,struct wh_footprint_plan *p){
    if(!d||!p||!d->width||!d->height||!d->depth_array||d->samples!=1||d->quality)return 0;
    if(d->alignment&&d->alignment!=4096&&d->alignment!=65536)return 0;
    struct wh_footprint_plan q={.desc=*d,.mips=1,.block=1,.bytes=1,.count=1};
    if(d->dimension==1){
        if(d->format||d->height!=1||d->depth_array!=1||d->mips!=1||
           d->layout!=1||d->width>UINT32_MAX)return 0;
    }else{
        if(d->dimension<2||d->dimension>4||d->width>16384||d->height>16384||
           d->depth_array>2048||d->layout>3||!wh_fp_format(d->format,&q.block,&q.bytes))return 0;
        if(d->dimension==2&&(d->height!=1||q.block!=1))return 0;
        if(d->dimension==4&&(d->width>2048||d->height>2048||q.block!=1))return 0;
        uint64_t extent=d->width;
        if(d->height>extent)extent=d->height;
        if(d->dimension==4&&d->depth_array>extent)extent=d->depth_array;
        uint32_t full=1;
        while(extent>1){extent>>=1;full++;}
        q.mips=d->mips?d->mips:full;
        if(q.mips>full)return 0;
        q.count=q.mips*(d->dimension==4?1:d->depth_array);
        if(q.count>WH_FOOTPRINT_MAX_SUBRESOURCES)return 0;
    }
    *p=q;return 1;
}
static inline uint32_t wh_fp_mip(uint32_t n,uint32_t mip){
    n>>=mip;return n?n:1;
}
/* Cursor is relative to the supplied base, and total excludes that base.
 * The final row is tight, while prior rows/slices consume full pitch. */
static inline int wh_fp_next(const struct wh_footprint_plan *p,uint32_t sub,uint64_t base,
    uint64_t *cursor,struct wh_footprint *out){
    if(!p||!cursor||!out||sub>=p->count)return 0;
    uint32_t mip=sub%p->mips;
    uint32_t w=wh_fp_mip((uint32_t)p->desc.width,mip);
    uint32_t h=wh_fp_mip(p->desc.height,mip);
    uint32_t d=p->desc.dimension==4?wh_fp_mip(p->desc.depth_array,mip):1;
    uint64_t aw,ah,row,pitch,rows,offset,end,size,absolute;
    if(!wh_fp_align(w,p->block,&aw)||!wh_fp_align(h,p->block,&ah)||
       aw>UINT32_MAX||ah>UINT32_MAX||
       !wh_fp_mul(aw/p->block,p->bytes,&row)||!wh_fp_align(row,256,&pitch)||
       pitch>UINT32_MAX||!wh_fp_mul(ah/p->block,d,&rows)||!rows||
       !wh_fp_mul(rows-1,pitch,&size)||!wh_fp_add(size,row,&size)||
       !wh_fp_align(*cursor,512,&offset)||!wh_fp_add(offset,size,&end)||
       !wh_fp_add(base,offset,&absolute)||base>UINT64_MAX-end)return 0;
    *out=(struct wh_footprint){absolute,row,p->desc.format,(uint32_t)aw,(uint32_t)ah,d,(uint32_t)pitch,(uint32_t)(ah/p->block)};
    *cursor=end;return 1;
}
static inline int wh_fp_total(const struct wh_footprint_plan *p,uint32_t first,uint32_t count,
    uint64_t base,uint64_t *total){
    if(!p||!total||first>p->count||count>p->count-first)return 0;
    uint64_t cursor=0;struct wh_footprint scratch;
    for(uint32_t i=0;i<count;i++)if(!wh_fp_next(p,first+i,base,&cursor,&scratch))return 0;
    *total=cursor;return 1;
}
#endif
