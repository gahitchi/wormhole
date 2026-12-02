// SPDX-License-Identifier: GPL-3.0-only
// Independent public-SDK connectivity probe. No replacement providers,
// private interface IDs, account acquisition, or title-specific code.
#include <windows.h>
#include <XGameRuntime.h>
#include <XNetworking.h>
#include <cstdio>

int main()
{
    const HRESULT init = XGameRuntimeInitialize();
    std::printf("runtime_initialize=0x%08lx\n", static_cast<unsigned long>(init));
    // Observe the module selected by the documented public initializer.
    // A failed initialization may unload the DLL; absence is not proof
    // that no load was attempted.
    const HMODULE module = GetModuleHandleW(L"xgameruntime.dll");
    wchar_t path[32768]{};
    const DWORD length = module ? GetModuleFileNameW(module, path, ARRAYSIZE(path)) : 0;
    if (length != 0 && length < ARRAYSIZE(path)) {
        std::printf("runtime_module_path=%ls\n", path);
    } else {
        std::printf("runtime_module_path=unknown\n");
    }
    if (FAILED(init)) {
        return 2;
    }
    struct RuntimeGuard {
        ~RuntimeGuard() { XGameRuntimeUninitialize(); }
    } guard;

    XNetworkingConnectivityHint hint{};
    const HRESULT result = XNetworkingGetConnectivityHint(&hint);
    std::printf("connectivity_query=0x%08lx\n", static_cast<unsigned long>(result));
    if (FAILED(result)) {
        return 3;
    }
    std::printf("network_initialized=%u\n", static_cast<unsigned>(hint.networkInitialized));
    std::printf("connectivity_level_hint=%u\n", static_cast<unsigned>(hint.connectivityLevel));
    std::printf("endpoint_reachability=not_tested\n");
    std::printf("identity_and_entitlements=not_tested\n");
    // A successful query does not mean the network is ready or connected.
    return 0;
}
