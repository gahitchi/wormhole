// SPDX-License-Identifier: GPL-3.0-only
// Bind ONLY documented public PC GDK calls. Do not load private interfaces,
// infer entitlement, acquire accounts, or return invented readiness values.
#pragma once
#include <windows.h>
#include <XGameRuntime.h>
#include <XNetworking.h>
#include <XGame.h>
#include <XUser.h>
#include "runtime_session.h"

namespace wormhole::public_runtime {
struct VendorBackend final {
    Status initialize() noexcept { return static_cast<Status>(XGameRuntimeInitialize()); }
    void uninitialize() noexcept { XGameRuntimeUninitialize(); }
    Status title_available(bool& out) noexcept {
        std::uint32_t id = 0;
        const HRESULT result = XGameGetXboxTitleId(&id);
        out = SUCCEEDED(result);
        return static_cast<Status>(result);
    }
    Status connectivity(NetworkObservation& out) noexcept {
        XNetworkingConnectivityHint hint{};
        const HRESULT result = XNetworkingGetConnectivityHint(&hint);
        if (SUCCEEDED(result)) {
            out.initialized = hint.networkInitialized;
            out.level = static_cast<unsigned>(hint.connectivityLevel);
        }
        return static_cast<Status>(result);
    }
    Status user_capacity_available(bool& out) noexcept {
        std::uint32_t maximum = 0;
        const HRESULT result = XUserGetMaxUsers(&maximum);
        out = SUCCEEDED(result) && maximum != 0;
        return static_cast<Status>(result);
    }
    bool signout_supported() noexcept { return XUserIsSignOutPresent(); }
};
} // namespace wormhole::public_runtime
