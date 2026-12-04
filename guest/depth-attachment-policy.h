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
    if(samples==1)flags&=~WH_DEPTH_OPAQUE_HINT;
#endif
    return flags==2||flags==10?flags:UINT32_MAX;
}
#endif
