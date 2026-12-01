/* SPDX-License-Identifier: GPL-3.0-only
 * Synthetic little-endian fixture format, not a real Xbox ABI.
 * Serialize each uint32_t little-endian; no pointers or native padding on wire.
 */
#ifndef WORMHOLE_WIRE_V1_H
#define WORMHOLE_WIRE_V1_H
#include <stdint.h>
#define WH_MAGIC UINT32_C(0x57484f4c)
#define WH_VERSION UINT32_C(1)
enum wh_opcode { WH_ALLOC=1, WH_ALIAS=2, WH_RESIDENT=3, WH_UNMAP=4,
    WH_FILL=10, WH_COPY=11, WH_DISPATCH=12, WH_DRAW=13, WH_READ=20 };
struct wh_header { uint32_t magic,version,record_count; };
struct wh_record { uint32_t opcode,a,b,c,d,e,f,g; };
#endif
