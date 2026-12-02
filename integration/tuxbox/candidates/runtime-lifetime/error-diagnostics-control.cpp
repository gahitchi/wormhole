// SPDX-License-Identifier: GPL-3.0-only
// Independent exported-DLL diagnostics control; no platform services.
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <cstdio>

extern "C" {
__declspec(dllimport) HRESULT WINAPI InitializeApiImpl(UINT, UINT);
__declspec(dllimport) void WINAPI UninitializeApiImpl();
__declspec(dllimport) HRESULT WINAPI QueryApiImpl(const GUID*, const GUID*, void**);
__declspec(dllimport) void WINAPI XErrorReport(HRESULT, const char*);
}

int main() {
    const GUID unknown{0x9b21f847,0x75ef,0x4b93,{0xa9,0x2c,0x3c,0x1f,0x76,0x00,0x12,0x34}};
    if (FAILED(InitializeApiImpl(0, 0))) return 1;
    struct Guard { ~Guard() { UninitializeApiImpl(); } } guard;
    int sentinel = 0;
    void* out = &sentinel;
    const HRESULT before = QueryApiImpl(&unknown, &unknown, &out);
    if (before != E_NOINTERFACE || out != nullptr) return 2;
    XErrorReport(static_cast<HRESULT>(0x81234567u), nullptr);
    XErrorReport(static_cast<HRESULT>(0x81234567u), nullptr);
    XErrorReport(0x01234567, "WORMHOLE synthetic error message");
    XErrorReport(0, nullptr);
    out = &sentinel;
    if (QueryApiImpl(&unknown, &unknown, &out) != before || out != nullptr) return 3;
    std::puts("V07 ERROR DIAGNOSTICS CONTROL PASS");
    return 0;
}
