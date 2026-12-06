/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_RPC_CLIENT_H
#define WH_RPC_CLIENT_H
#include <winsock2.h>
#include <windows.h>
#include <stdint.h>
#include <stddef.h>
typedef struct { SOCKET socket; CRITICAL_SECTION lock; int ready; uint8_t *arena; } WhRpc;
int wh_rpc_connect(WhRpc *rpc);
int32_t wh_rpc_call(WhRpc *rpc,uint32_t op,const void *body,size_t n,void *out,size_t out_n);
/* Private output must be discarded on ANY error. Partial transport
 * failure can change it; never pass caller-visible or mapped title memory. */
int32_t wh_rpc_call_private(WhRpc *rpc,uint32_t op,const void *body,size_t n,void *out,size_t out_n);
int32_t wh_rpc_upload(WhRpc *rpc,uint64_t buffer,uint64_t offset,const void *data,size_t n);
void wh_rpc_disconnect(WhRpc *rpc);
void wh_put32(uint8_t *p,uint32_t n);
void wh_put64(uint8_t *p,uint64_t n);
uint32_t wh_get32(const uint8_t *p);
uint64_t wh_get64(const uint8_t *p);
#endif
