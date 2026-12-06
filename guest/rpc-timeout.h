/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_RPC_TIMEOUT_H
#define WH_RPC_TIMEOUT_H
#include <stdint.h>
/* These are response inactivity bounds, not whole-title deadlines. Keep
 * ordinary operations and connection setup short. JIT jobs may queue for
 * 300s before bounded compilation and validation. Raw graphics can also
 * normalize both stages; allow additional bounded scheduler waits. */
#define WH_RPC_NORMAL_TIMEOUT_MS UINT32_C(30000)
#define WH_RPC_COMPILER_TIMEOUT_MS UINT32_C(1200000)
static inline uint32_t wh_rpc_response_timeout(uint32_t op,int compute_jit,
        int graphics_jit,int raw_jit,int normalize){
    switch(op){
    case 35: case 71:
        return compute_jit?WH_RPC_COMPILER_TIMEOUT_MS:WH_RPC_NORMAL_TIMEOUT_MS;
    case 67: case 93: case 100: case 102: case 104: case 107:
        return graphics_jit?WH_RPC_COMPILER_TIMEOUT_MS:WH_RPC_NORMAL_TIMEOUT_MS;
    case 123:
        return raw_jit||normalize?WH_RPC_COMPILER_TIMEOUT_MS:WH_RPC_NORMAL_TIMEOUT_MS;
    default:
        return WH_RPC_NORMAL_TIMEOUT_MS;
    }
}
#endif
