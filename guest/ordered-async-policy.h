// SPDX-License-Identifier: GPL-3.0-only
#ifndef WH_ORDERED_ASYNC_POLICY_H
#define WH_ORDERED_ASYNC_POLICY_H
#include <stdint.h>
/* Pure wire eligibility; guest ownership and state checks remain mandatory.
 * Keep in sync with the native ordered_compute_async admission contract. */
static inline int wh_async_image_op(uint64_t op){
    switch(op){
    case 0: case 1: case 2: case 4: case 5: case 7: case 8: case 9:
    case 10: case 13: case 14: case 15:return 1;
    default:return 0;
    }
}
static inline int wh_async_ordered_allowed(int enabled,int has_work,int native_only,
    int image_ops_ok,int inline_roots,int explicit_barriers,int timestamps,int enhanced){
    return enabled&&has_work&&native_only&&image_ops_ok&&!inline_roots&&
        !explicit_barriers&&!timestamps&&!enhanced;
}
#endif
