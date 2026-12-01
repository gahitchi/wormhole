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
/* V06C: zero-initialized coherent buffers, session-local non-reused IDs.
 * Total 16 MiB logical/64 MiB allocated, max 64 objects. Fill/copy are
 * real synchronous GPU submissions; read/write are mapped host operations.
 * These IDs are distinct from V04 batch-local resource IDs. */
int32_t wh_native_buffer_create_v2(uint64_t id,uint64_t size,uint64_t *out);
int32_t wh_native_buffer_write_v2(uint64_t id,uint64_t buffer,uint64_t offset,const uint8_t *data,size_t n);
int32_t wh_native_buffer_read_v2(uint64_t id,uint64_t buffer,uint64_t offset,uint8_t *out,size_t n);
int32_t wh_native_buffer_fill_v2(uint64_t id,uint64_t buffer,uint64_t offset,uint64_t size,uint32_t value);
int32_t wh_native_buffer_copy_v2(uint64_t id,uint64_t src,uint64_t so,uint64_t dst,uint64_t doff,uint64_t size);
int32_t wh_native_buffer_destroy_v2(uint64_t id,uint64_t buffer);
/* 1..4096 little-endian records of five u64s: src, so, dst, doff, size.
 * The entire batch is validated before recording. Exactly one GPU submit. */
int32_t wh_native_buffer_copy_many_v2(uint64_t id,const uint8_t *input,size_t len);
/* Persistent RGBA8 single mip/layer render target. Each 48-byte LE record
 * is six u64s: clear {1,image,Rbits,Gbits,Bbits,Abits}; pitched read
 * {2,image,buffer,offset,row_pitch,0}. Whole batch validates first.
 * Images and buffers share the session's ID and budget namespace. */
int32_t wh_native_image_create_v2(uint64_t id,uint32_t width,uint32_t height,uint64_t *out);
int32_t wh_native_image_destroy_v2(uint64_t id,uint64_t image);
int32_t wh_native_image_batch_v2(uint64_t id,const uint8_t *input,size_t len);
/* Exact registered guest root/VS/PS bytes, each prefixed by a u32 length
 * (three lengths first). Persistent graphics profile: four pixel SGPRs,
 * no descriptors, one RGBA8 attachment, triangle list. Image opcode 3:
 * {3,image,pipeline,rg_bits,ba_bits,packed_xywh_u16}. */
int32_t wh_native_graphics_create_v2(uint64_t id,const uint8_t *input,size_t len,uint64_t *out);
int32_t wh_native_graphics_destroy_v2(uint64_t id,uint64_t pipeline);
/* Device-local bounded heap / nonoverlapping buffer windows. */
int32_t wh_native_heap_create_v2(uint64_t id,uint64_t size,uint64_t *out);
int32_t wh_native_heap_destroy_v2(uint64_t id,uint64_t heap);
int32_t wh_native_placed_create_v2(uint64_t id,uint64_t heap,uint64_t offset,uint64_t size,uint64_t *out);
int32_t wh_native_placed_destroy_v2(uint64_t id,uint64_t resource);
int32_t wh_native_committed_create_v2(uint64_t id,uint64_t size,uint64_t *out);
/* At most one outstanding copy batch. Returns an actual Vulkan timeline
 * ticket without waiting for that submission. Other resource operations
 * drain pending work before touching GPU objects; wait_ticket is explicit. */
int32_t wh_native_buffer_copy_async_v2(uint64_t id,const uint8_t *input,size_t len,uint64_t *ticket);
int32_t wh_native_wait_ticket_v2(uint64_t id,uint64_t ticket);
/* V06Q: exact registered compute root+CS identity, one bounded wave64
 * dispatch into a checked 256-byte guest buffer range. */
int32_t wh_native_compute_create_v2(uint64_t id,const uint8_t *input,size_t len,uint64_t *out);
int32_t wh_native_compute_destroy_v2(uint64_t id,uint64_t pipeline);
int32_t wh_native_compute_dispatch_v2(uint64_t id,uint64_t pipeline,uint64_t buffer,uint64_t offset);
/* 1..64 records, each little-endian pipeline, buffer, offset (three u64). */
int32_t wh_native_compute_batch_v2(uint64_t id,const uint8_t *input,size_t len);
/* V06S: opt-in fixed-extent single-plane native X11 presentation. */
int32_t wh_native_present_v2(uint64_t id,uint64_t image,uint64_t token);
#ifdef __cplusplus
}
#endif
#endif
