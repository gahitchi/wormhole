/* SPDX-License-Identifier: GPL-3.0-only */
#include <windows.h>
#include <initguid.h>
#include <d3d12.h>
#include <stdint.h>
#include <stdio.h>

typedef void (WINAPI *Slot)(void);
typedef HRESULT (WINAPI *Factory)(void *, const void *, const GUID *, void **);
typedef D3D12_HEAP_PROPERTIES *(WINAPI *Properties)(
    D3D12_HEAP_PROPERTIES *, void *, UINT, D3D12_HEAP_TYPE);

int main(void)
{
    HMODULE module = LoadLibraryW(L"d3d12_xs_native.dll");
    if (!module) return 1;
    Factory factory = (Factory)(Slot)GetProcAddress(module, "D3D12XboxCreateDevice");
    if (!factory) return 2;
    uint32_t params[16] = {0x20002, 0, UINT32_MAX, 0, 0, 0, UINT32_MAX, UINT32_MAX};
    void *device = NULL;
    if (FAILED(factory(NULL, params, &IID_ID3D12Device, &device)) || !device) return 3;
    Slot *table = *(Slot **)device;
    Properties query = (Properties)table[26];
    static const struct {
        D3D12_HEAP_TYPE type;
        D3D12_CPU_PAGE_PROPERTY page;
        D3D12_MEMORY_POOL pool;
    } cases[] = {
        {D3D12_HEAP_TYPE_DEFAULT, D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE, D3D12_MEMORY_POOL_L1},
        {D3D12_HEAP_TYPE_UPLOAD, D3D12_CPU_PAGE_PROPERTY_WRITE_COMBINE, D3D12_MEMORY_POOL_L0},
        {D3D12_HEAP_TYPE_READBACK, D3D12_CPU_PAGE_PROPERTY_WRITE_BACK, D3D12_MEMORY_POOL_L0}
    };
    for (unsigned i = 0; i < sizeof(cases) / sizeof(cases[0]); ++i) {
        D3D12_HEAP_PROPERTIES props = {0};
        if (query(&props, device, 1, cases[i].type) != &props ||
            props.Type != D3D12_HEAP_TYPE_CUSTOM || props.CPUPageProperty != cases[i].page ||
            props.MemoryPoolPreference != cases[i].pool ||
            props.CreationNodeMask != 1 || props.VisibleNodeMask != 1) return 4 + i;
    }
    if (((ULONG (WINAPI *)(void *))table[2])(device) != 0) return 7;
    FreeLibrary(module);
    puts("V07 discrete heap properties passed");
    return 0;
}
