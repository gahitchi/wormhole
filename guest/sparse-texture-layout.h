/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_SPARSE_TEXTURE_LAYOUT_H
#define WH_SPARSE_TEXTURE_LAYOUT_H
#include <stdint.h>
#include <string.h>
#define WH_ST_PAGE UINT64_C(65536)
#define WH_ST_LIMIT 4096u
typedef struct {
    uint32_t width,height,layers,mips,standard,tw,th,tail_tiles,standard_tiles,per_layer,total;
    uint32_t nx[15],ny[15],start[15];
} WhSparseTextureLayout;
typedef struct {uint32_t mip,layer,x,y,tail,span;} WhSparseTextureTile;
static inline uint32_t wh_st_dim(uint32_t n,uint32_t m){n>>=m;return n?n:1;}
static inline uint32_t wh_st_ceil(uint32_t n,uint32_t d){return n/d+(n%d!=0);}
static inline int wh_st_format(uint32_t f,uint32_t *block,uint32_t *element,uint32_t *tw,uint32_t *th){
    *block=1;
    switch(f){
    case 61:*element=1;*tw=256;*th=256;return 1;
    case 28:case 87:*element=4;*tw=128;*th=128;return 1;
    case 10:*element=8;*tw=128;*th=64;return 1;
    case 71:*block=4;*element=8;*tw=512;*th=256;return 1;
    case 77:case 98:*block=4;*element=16;*tw=256;*th=256;return 1;
    default:return 0;
    }
}
/* Driver-reported packing is allowed only for undefined-swizzle textures.
 * Standard tiles must agree with the documented 64 KiB format geometry.
 * One opaque tail per array slice; shared multi-layer tails are rejected. */
static inline int wh_st_layout(WhSparseTextureLayout *out,uint32_t format,const uint64_t g[13]){
    WhSparseTextureLayout l={0};uint32_t block,element,tw,th;
    if(!wh_st_format(format,&block,&element,&tw,&th)||!g[0]||g[0]>16384||!g[1]||g[1]>16384||
       !g[2]||g[2]>2048||!g[3]||g[3]>15||g[4]>g[3]||g[5]!=tw||g[6]!=th||
       g[7]!=WH_ST_PAGE||!g[8]||g[8]%WH_ST_PAGE||g[12]>1)return 0;
    l.width=(uint32_t)g[0];l.height=(uint32_t)g[1];l.layers=(uint32_t)g[2];
    l.mips=(uint32_t)g[3];l.standard=(uint32_t)g[4];l.tw=tw;l.th=th;
    if((l.width>>(l.mips-1))==0&&(l.height>>(l.mips-1))==0)return 0;
    for(uint32_t m=0;m<l.standard;m++){
        l.nx[m]=wh_st_ceil(wh_st_dim(l.width,m),tw);l.ny[m]=wh_st_ceil(wh_st_dim(l.height,m),th);
        l.start[m]=l.standard_tiles;
        uint64_t n=(uint64_t)l.nx[m]*l.ny[m];
        if(n>WH_ST_LIMIT-l.standard_tiles)return 0;
        l.standard_tiles+=(uint32_t)n;
    }
    if(l.standard<l.mips){
        if(!g[10]||g[10]%WH_ST_PAGE||g[10]/WH_ST_PAGE>WH_ST_LIMIT||
           g[9]%WH_ST_PAGE||(l.layers>1&&(g[12]||g[11]<g[10]||g[11]%WH_ST_PAGE)))return 0;
        if(g[9]>g[8]||g[10]>g[8]-g[9]||
           (l.layers>1&&g[11]>(g[8]-g[9]-g[10])/(l.layers-1)))return 0;
        /* Tier 2 cannot pack a mip with a complete standard tile. */
        if(wh_st_dim(l.width,l.standard)>=tw&&wh_st_dim(l.height,l.standard)>=th)return 0;
        l.tail_tiles=(uint32_t)(g[10]/WH_ST_PAGE);
    }else if(g[9]||g[10]||g[11]||g[12])return 0;
    l.per_layer=l.standard_tiles+l.tail_tiles;
    if(!l.per_layer||l.per_layer>WH_ST_LIMIT/l.layers)return 0;
    l.total=l.per_layer*l.layers;
    if((uint64_t)l.total*WH_ST_PAGE>g[8])return 0;
    *out=l;return 1;
}
static inline int wh_st_index(const WhSparseTextureLayout *l,uint32_t sub,uint32_t x,uint32_t y,uint32_t z,uint32_t *out){
    if(sub>=l->layers*l->mips||z)return 0;
    uint32_t m=sub%l->mips,layer=sub/l->mips;
    if(m>=l->standard){
        if(y||x>=l->tail_tiles)return 0;
        *out=layer*l->per_layer+l->standard_tiles+x;return 1;
    }
    if(x>=l->nx[m]||y>=l->ny[m])return 0;
    *out=layer*l->per_layer+l->start[m]+y*l->nx[m]+x;return 1;
}
static inline int wh_st_tile(const WhSparseTextureLayout *l,uint32_t index,WhSparseTextureTile *out){
    if(index>=l->total)return 0;
    WhSparseTextureTile t={0};t.layer=index/l->per_layer;
    uint32_t at=index%l->per_layer;
    if(at>=l->standard_tiles){t.tail=1;t.mip=l->standard;t.x=at-l->standard_tiles;t.span=l->tail_tiles;*out=t;return 1;}
    for(uint32_t m=0;m<l->standard;m++)if(at<l->start[m]+l->nx[m]*l->ny[m]){
        t.mip=m;at-=l->start[m];t.x=at%l->nx[m];t.y=at/l->nx[m];t.span=1;*out=t;return 1;
    }
    return 0;
}
#endif
