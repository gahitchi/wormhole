/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_NATIVE_RESOURCE_POLICY_H
#define WH_NATIVE_RESOURCE_POLICY_H
#include <stdint.h>
/* Numeric wire values deliberately independent of Windows SDK headers.
 * A successful plan is semantic admission, not physical GPU support.
 * Keep raw descriptor/flags in the resource; never infer console metadata. */
enum wh_resource_profile { WH_RESOURCE_REJECT=0, WH_RESOURCE_PLAIN,
    WH_RESOURCE_NO_METADATA, WH_RESOURCE_OPAQUE_ATTACHMENT };
enum wh_clear_class { WH_CLEAR_NONE=0, WH_CLEAR_FLOAT, WH_CLEAR_UINT, WH_CLEAR_SINT };
struct wh_native_resource_plan {
    unsigned profile, usage, texel_bytes, channels, clear_class;
};
static inline unsigned wh_integer_class(unsigned format){
    switch(format){
    case 3:case 12:case 17:case 30:case 36:case 42:case 50:case 57:case 62:return WH_CLEAR_UINT;
    case 4:case 14:case 18:case 32:case 38:case 43:case 52:case 59:case 64:return WH_CLEAR_SINT;
    default:return WH_CLEAR_NONE;
    }
}
static inline struct wh_native_resource_plan wh_native_resource_plan(
    unsigned dimension,uint64_t width,unsigned height,unsigned layers,unsigned mips,
    unsigned format,unsigned samples,unsigned quality,unsigned layout,uint64_t alignment,unsigned flags){
    const struct wh_native_resource_plan rejected={0};
    struct wh_native_resource_plan p={0};
    if(dimension!=3||!width||width>16384||!height||height>16384||
       layers!=1||mips!=1||samples!=1||quality||layout!=0||
       (alignment&&alignment!=65536))return rejected;
    switch(format){
#define WH_FORMAT(dxgi,vk,bytes,gfx,nchannels,execution,xg,general,clear,storage) case dxgi: if(general){p.texel_bytes=bytes;p.channels=nchannels;p.clear_class=(clear)?WH_CLEAR_FLOAT:wh_integer_class(format);}break;
#include "retail-formats.def"
#undef WH_FORMAT
    default:break;
    }
    if(!p.texel_bytes)return rejected;
    const unsigned usage=flags&13u,modifier=flags&~13u;
    if(modifier==0)p.profile=WH_RESOURCE_PLAIN;
    else if(modifier==0x00300000u)p.profile=WH_RESOURCE_NO_METADATA;
    else if(modifier==0x00c00000u&&(usage==1u||usage==5u))p.profile=WH_RESOURCE_OPAQUE_ATTACHMENT;
    else return rejected;
    if(usage==8u||(format==67&&usage!=0)||
       ((usage&4u)&&(format==29||format==67||format==91))||
       ((usage&1u)&&p.clear_class==WH_CLEAR_NONE))return rejected;
    p.usage=usage;
    return p;
}
/* Append a reservation transactionally. Item extents may have final padding
 * supplied by the aggregate rather than the underlying guest layout. */
static inline int wh_resource_append(uint64_t *end,uint64_t *maximum,
    uint64_t bytes,uint64_t alignment,uint64_t *offset){
    if(!bytes||bytes==UINT64_MAX||!alignment||(alignment&(alignment-1))||
       *end>UINT64_MAX-(alignment-1))return 0;
    uint64_t start=(*end+alignment-1)&~(alignment-1);
    if(bytes>UINT64_MAX-start)return 0;
    *offset=start;*end=start+bytes;
    if(alignment>*maximum)*maximum=alignment;
    return 1;
}
static inline int wh_resource_finish(uint64_t end,uint64_t alignment,uint64_t *total){
    if(!alignment||(alignment&(alignment-1))||end>UINT64_MAX-(alignment-1))return 0;
    uint64_t rounded=(end+alignment-1)&~(alignment-1);
    if(rounded==UINT64_MAX||!rounded)return 0;
    *total=rounded;return 1;
}
#endif
