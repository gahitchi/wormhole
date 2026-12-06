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
#endif
