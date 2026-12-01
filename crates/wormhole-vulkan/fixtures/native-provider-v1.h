/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_NATIVE_PROVIDER_V1_H
#define WH_NATIVE_PROVIDER_V1_H
#include <stddef.h>
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif
/* Linux host ABI, not guest Xbox ABI. Returns version 1. */
uint32_t wh_native_abi_version(void);
/* input: complete little-endian V04 command stream, 12..16396 bytes.
 * shader_dir: absolute UTF-8 path, explicit length, no NUL.
 * output: exact concatenated readback length, 1..16 MiB.
 * All pointers non-null, valid and disjoint for the call; no concurrent
 * mutation. Caller owns all buffers. Synchronous, no persistent resources.
 * Output unchanged on failure: -1 invalid, -2 size mismatch, -3 backend,
 * -4 caught Rust panic. Success 0 means Vulkan readback verified.
 * A driver abort or process termination cannot be caught.
 */
int32_t wh_native_execute_v1(const uint8_t *input, size_t input_len,
    const uint8_t *shader_dir, size_t shader_dir_len,
    uint8_t *output, size_t output_len);
/* V2 sessions: feature bits mesh=1, draw_parameters=2, BC=4,
 * descriptor indexing=8, translated integer=16 (implies BDA), BDA=32.
 * -5 means the session was not opened with the required features.
 * Session IDs are process-local, never reused. Close invalidates the ID.
 * Session and timeline persist; each submitted V04 stream is self-contained.
 * Calls are serialized. Keep shader files immutable during session lifetime.
 */
uint32_t wh_native_session_abi_version(void);
int32_t wh_native_open_v2(const uint8_t *dir,size_t len,uint32_t features,uint64_t *out);
int32_t wh_native_submit_v2(uint64_t id,const uint8_t *input,size_t len,uint8_t *out,size_t n);
int32_t wh_native_timeline_v2(uint64_t id,uint64_t *out);
int32_t wh_native_close_v2(uint64_t id);
#ifdef __cplusplus
}
#endif
#endif
