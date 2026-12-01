/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_XMEM_BACKING_H
#define WH_XMEM_BACKING_H
#include <windows.h>
#include <stdint.h>
#define WH_PAGE UINT64_C(65536)
#define WH_MAX_RUNS 256
typedef struct { uint64_t address,bytes; } WhBackingRun;
typedef void (WINAPI *WhReleaseBacking)(uint64_t);
typedef struct {
    HMODULE module;
    WhReleaseBacking release;
    uint64_t base,bytes,cookie;
    uint32_t count;
    WhBackingRun runs[WH_MAX_RUNS];
} WhBacking;
/* Output must be zero initialized, and not already own a hold.
 * A successful acquisition owns exactly one XMem hold and DLL reference.
 * No pointer is valid in the separate Linux host address space. */
HRESULT wh_backing_acquire(uint64_t base,uint64_t bytes,WhBacking *out);
/* Short-lived CPU access preserving XMem write-watch tracking. Dense-only
 * profile: reject holes rather than treating address zero as a pointer.
 * Release with wh_backing_release before returning to long-lived work. */
HRESULT wh_access_acquire(uint64_t base,uint64_t bytes,WhBacking *out);
void wh_backing_release(WhBacking *backing);
/* Map a guest interval to host pieces in guest order. Transactional:
 * required count is returned on insufficient capacity, no pieces written. */
HRESULT wh_backing_project(const WhBacking *b,uint64_t address,uint64_t bytes,WhBackingRun *out,uint32_t *count);
#endif
