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
#ifdef __cplusplus
}
#endif
#endif
