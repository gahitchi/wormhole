/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_RETAIL_LAYOUT_ABI_H
#define WH_RETAIL_LAYOUT_ABI_H
#include <stdint.h>
/* Stable 32-bit wire values, independent of the installed MinGW SDK.
 * See Microsoft DirectX enhanced-barrier spec and D3D12 constants.
 * Only layouts already handled by the provider are named here.
 * https://microsoft.github.io/DirectX-Specs/d3d/D3D12EnhancedBarriers.html
 * https://learn.microsoft.com/en-us/windows/win32/direct3d12/constants
 */
#define WH_BARRIER_LAYOUT_UNDEFINED UINT32_MAX
#define WH_BARRIER_LAYOUT_COMMON 0u
#define WH_BARRIER_LAYOUT_GENERIC_READ 1u
#define WH_BARRIER_LAYOUT_RENDER_TARGET 2u
#define WH_BARRIER_LAYOUT_UNORDERED_ACCESS 3u
#define WH_BARRIER_LAYOUT_DEPTH_STENCIL_WRITE 4u
#define WH_BARRIER_LAYOUT_DEPTH_STENCIL_READ 5u
#define WH_BARRIER_LAYOUT_SHADER_RESOURCE 6u
#define WH_BARRIER_LAYOUT_COPY_SOURCE 7u
#define WH_BARRIER_LAYOUT_COPY_DEST 8u
#define WH_BARRIER_LAYOUT_RESOLVE_SOURCE 9u
#define WH_STRUCTURED_STRIDE_MAX 2048u
#endif
