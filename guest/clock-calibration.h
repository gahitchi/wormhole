/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_CLOCK_CALIBRATION_H
#define WH_CLOCK_CALIBRATION_H
#include <stdint.h>
/* The native sample occurs within the guest RPC bracket. Use the midpoint
 * in QPC ticks, not the Linux clock epoch. Bound uncertainty by half the
 * bracket (rounded up to a whole tick), one extra tick for QPC
 * quantization, plus driver maximum deviation.
 * Five milliseconds is a conservative admission ceiling, not a precision
 * guarantee; choose the smallest bound from up to three real samples. */
#define WH_CALIBRATION_MAX_NS UINT64_C(5000000)
static inline int wh_calibration_bracket(uint64_t before,uint64_t after,uint64_t frequency,
    uint64_t deviation,uint64_t *cpu,uint64_t *bound){
    if(!frequency||after<before||deviation>WH_CALIBRATION_MAX_NS||!cpu||!bound)return 0;
    uint64_t span=after-before,half=span/2+span%2;
    __uint128_t numerator=((__uint128_t)half+1)*UINT64_C(1000000000);
    __uint128_t ns=(numerator+frequency-1)/frequency+deviation;
    if(ns>WH_CALIBRATION_MAX_NS)return 0;
    *cpu=before+span/2;*bound=(uint64_t)ns;return 1;
}
#endif
