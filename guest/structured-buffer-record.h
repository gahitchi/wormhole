/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_STRUCTURED_BUFFER_RECORD_H
#define WH_STRUCTURED_BUFFER_RECORD_H
#include <stdint.h>
#include <string.h>
/* GFX10 SQ_BUF_RSRC: count elements, retain stride, check index and
 * in-element offset (OOB_SELECT=0). Neither SRV nor UAV encodes an
 * access bit in this record; access permission belongs to the view API.
 * This only constructs guest descriptor bytes, not a native GPU address. */
static inline const char *wh_structured_buffer_record(uint64_t width,uint64_t address,
    uint64_t first,uint32_t elements,uint32_t stride,uint32_t stride_limit,
    int allowed,uint32_t flags,uint32_t record[8],
    const char *(*mapping)(uint64_t,uint64_t,uint64_t *)){
    const uint64_t limit=UINT64_C(1)<<48;
    if(flags||!stride||stride%4||stride>stride_limit||stride>0x3fffu)return "structured-format";
    if(!allowed)return "structured-access";
    const uint64_t bytes=(uint64_t)elements*stride;
    if(!elements||first>width/stride||bytes>width-first*stride)return "element-range";
    if(!address||address%4||address>=limit||width>limit-address)return "address-range";
    const uint64_t base=address+first*stride;
    uint64_t checked=base;
    const char *reason=mapping(base,bytes,&checked);
    if(reason)return reason;
    const uint32_t words[8]={(uint32_t)base,(uint32_t)(base>>32)|(stride<<16),
        elements,0xfacu|(22u<<12)|(1u<<24),0,0,0,0};
    memcpy(record,words,sizeof(words));return NULL;
}
/* Scalar typed GFX10 buffer formats. These are element-count SRDs,
 * not byte-count raw descriptors. Keep packed/vector formats outside
 * this scalar contract until their component encoding is qualified. */
static inline unsigned wh_typed_buffer_format(unsigned format,unsigned *bytes){
    switch(format){
    case 41:*bytes=4;return 22; /* R32_FLOAT */
    case 42:*bytes=4;return 20; /* R32_UINT */
    case 43:*bytes=4;return 21; /* R32_SINT */
    case 54:*bytes=2;return 13; /* R16_FLOAT */
    case 56:*bytes=2;return 7;  /* R16_UNORM */
    case 57:*bytes=2;return 11; /* R16_UINT */
    case 58:*bytes=2;return 8;  /* R16_SNORM */
    case 59:*bytes=2;return 12; /* R16_SINT */
    case 61:*bytes=1;return 1;  /* R8_UNORM */
    case 62:*bytes=1;return 5;  /* R8_UINT */
    case 63:*bytes=1;return 2;  /* R8_SNORM */
    case 64:*bytes=1;return 6;  /* R8_SINT */
    default:*bytes=0;return 0;
    }
}
static inline const char *wh_typed_buffer_record(uint64_t width,uint64_t address,
    uint64_t first,uint32_t elements,uint32_t format,uint32_t stride,
    int allowed,uint32_t flags,uint32_t record[8],
    const char *(*mapping)(uint64_t,uint64_t,uint64_t *)){
    unsigned texel=0,code=wh_typed_buffer_format(format,&texel);
    const uint64_t limit=UINT64_C(1)<<48;
    if(!code||stride||flags)return "typed-format";
    if(!allowed)return "typed-access";
    const uint64_t bytes=(uint64_t)elements*texel;
    if(!elements||first>width/texel||bytes>width-first*texel)return "element-range";
    if(!address||address%texel||address>=limit||width>limit-address)return "address-range";
    const uint64_t base=address+first*texel;uint64_t checked=base;
    const char *reason=mapping(base,bytes,&checked);if(reason)return reason;
    const uint32_t words[8]={(uint32_t)base,(uint32_t)(base>>32)|(texel<<16),
        elements,4u|(1u<<9)|(code<<12)|(1u<<24),0,0,0,0};
    memcpy(record,words,sizeof(words));return NULL;
}
#endif
