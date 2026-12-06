// SPDX-License-Identifier: GPL-3.0-only
#ifndef WH_DEPTH_ATTACHMENT_POLICY_H
#define WH_DEPTH_ATTACHMENT_POLICY_H
#include <stdint.h>
/* Native opaque depth attachment candidate. 0x00800000 was observed
 * with a typeless depth allocation; its exact console metadata semantics
 * have not been independently recovered. It is NOT a generic ignored mask.
 * Enable only for the explicitly qualified native-only candidate build. */
#define WH_DEPTH_OPAQUE_HINT UINT32_C(0x00800000)
static inline uint32_t wh_depth_attachment_flags(uint32_t format,uint32_t samples,uint32_t flags){
    switch(format){
    case 19:case 20:case 39:case 40:case 44:case 45:case 53:case 55:break;
    default:return UINT32_MAX;
    }
    if(samples!=1&&samples!=2&&samples!=4&&samples!=8)return UINT32_MAX;
#if defined(WH_ENABLE_OPAQUE_DEPTH_HINT) && WH_ENABLE_OPAQUE_DEPTH_HINT == 1
    // Explicit native-only candidate for the reference-observed paired
    // modifier on typeless, single-sample depth. The actual retail slot
    // 133 request is 0x04800002, initial shader-read layout. Preserve
    // original descriptor bits in Resource; only lower native usage.
    // No storage, extra modifier combinations, or CPU layout is inferred.
    if(samples==1&&(format==19||format==39||format==44||format==53)&&
       flags==UINT32_C(0x04800002))return 2;
    if(samples==1)flags&=~WH_DEPTH_OPAQUE_HINT;
#endif
    return flags==2||flags==10?flags:UINT32_MAX;
}
/* Reference-observed typeless single-sample depth allocation family.
 * Metadata queries only: never use this to normalize creation, descriptors,
 * clears, state transitions or guest backing. High bits remain opaque.
 * The ordinary depth query supplies physical extent; no fixed size table. */
static inline int wh_depth_reference_query_flags(uint32_t format,uint32_t samples,uint32_t flags){
    if(samples!=1||(format!=19&&format!=39&&format!=44&&format!=53))return 0;
    /* Full Cartesian reference matrix: four independent modifier groups,
     * with 0x00300000 indivisible, and ordinary depth or depth+storage.
     * Unknown bits and partial modifier groups are not admitted. */
    const uint32_t mask=UINT32_C(0x84b00000);
    const uint32_t usage=flags&~mask,group=flags&UINT32_C(0x00300000);
    return flags!=2&&(usage==2||usage==6)&&(group==0||group==UINT32_C(0x00300000));
}
#endif
