/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_NATIVE_SAMPLER_FILTER_H
#define WH_NATIVE_SAMPLER_FILTER_H
#include <stdint.h>
/* Normalize ordinary D3D12 filter encoding to the already implemented
 * 21-word retail sampler contract. Reject reserved bit combinations. */
struct wh_sampler_filter {uint32_t min,mag,mip,reduction,comparison,aniso;};
static inline int wh_sampler_filter(uint32_t filter,uint32_t cmp,uint32_t aniso,struct wh_sampler_filter *out){
    if(!out||(filter&~0x1d5u))return 0;
    uint32_t reduction=(filter>>7)&3u, low=filter&0x7fu;
    struct wh_sampler_filter f={0};
    if(low==0x55u){
        if(!aniso||aniso>16||(aniso&(aniso-1)))return 0;
        f.min=3;f.mag=3;f.mip=2;f.aniso=aniso;
    }else{
        if(low&~0x15u)return 0;
        f.min=(low&0x10u)?2:1;
        f.mag=(low&4u)?2:1;
        f.mip=(low&1u)?2:1;
        f.aniso=1;
    }
    /* The existing packed sampler representation has no distinct enable
     * for comparison NEVER vs ordinary reduction. Fail closed here. */
    if(reduction==1){
        if(cmp<2||cmp>8)return 0;
        f.comparison=cmp;
    }else if(reduction>=2){f.reduction=reduction-1;}
    *out=f;return 1;
}
#endif
