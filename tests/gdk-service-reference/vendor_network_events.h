// SPDX-License-Identifier: GPL-3.0-only
// Independent public PC GDK notification control. No endpoint traffic,
// user identity, service emulation, console ABI or title inputs.
#pragma once
#include <windows.h>
#include <XNetworking.h>
#include <XTaskQueue.h>
#include <atomic>
#include <cstdio>

namespace wormhole::public_runtime {
struct NetworkEvents {
    std::atomic<unsigned> received{0};
    std::atomic<unsigned> invalid{0};
};

inline void CALLBACK record_network_hint(void* context,
                                        const XNetworkingConnectivityHint* hint) noexcept {
    auto& events = *static_cast<NetworkEvents*>(context);
    if (!hint) {
        events.invalid.fetch_add(1, std::memory_order_relaxed);
        return;
    }
    // Never infer endpoint reachability or initialization from level.
    // Count only callbacks genuinely delivered by the vendor runtime.
    events.received.fetch_add(1, std::memory_order_release);
}

inline int network_events_probe() noexcept {
    XTaskQueueHandle queue = nullptr;
    const HRESULT create = XTaskQueueCreate(XTaskQueueDispatchMode::Manual,
                                           XTaskQueueDispatchMode::Manual, &queue);
    std::printf("network_queue_create=0x%08lx\n", static_cast<unsigned long>(create));
    if (FAILED(create)) return 6;
    // Static context survives even an unexpected unregister/cleanup failure.
    // Process scope is limited to this one independent probe.
    static NetworkEvents state;
    XTaskQueueRegistrationToken token{};
    const HRESULT result = XNetworkingRegisterConnectivityHintChanged(
        queue, &state, record_network_hint, &token);
    std::printf("network_register=0x%08lx\n", static_cast<unsigned long>(result));
    bool initial = false, removed = false, quiet = false;
    if (SUCCEEDED(result)) {
        const ULONGLONG start = GetTickCount64();
        while (state.received.load(std::memory_order_acquire) == 0 &&
               state.invalid.load(std::memory_order_relaxed) == 0 &&
               GetTickCount64() - start < 2000) {
            const bool work = XTaskQueueDispatch(queue, XTaskQueuePort::Work, 0);
            const bool completion = XTaskQueueDispatch(queue, XTaskQueuePort::Completion, 0);
            if (!work && !completion) Sleep(1);
        }
        initial = state.received.load(std::memory_order_acquire) != 0;
        // Outside the callback, on the owner thread. Never wait from within
        // the callback itself. The enclosing process has a hard deadline.
        removed = XNetworkingUnregisterConnectivityHintChanged(token, true);
        if (removed) {
            const unsigned before = state.received.load(std::memory_order_acquire);
            for (unsigned i = 0; i < 32; ++i) {
                XTaskQueueDispatch(queue, XTaskQueuePort::Work, 0);
                XTaskQueueDispatch(queue, XTaskQueuePort::Completion, 0);
            }
            quiet = before == state.received.load(std::memory_order_acquire);
        }
    }
    XTaskQueueCloseHandle(queue);
    std::printf("network_initial_notification=%u\nnetwork_unregister_completed=%u\nnetwork_post_unregister_quiet=%u\n",
                static_cast<unsigned>(initial),static_cast<unsigned>(removed),static_cast<unsigned>(quiet));
    std::printf("network_invalid_callback=%u\n",static_cast<unsigned>(state.invalid.load()!=0));
    const bool pass = SUCCEEDED(result) && initial && removed && quiet && state.invalid.load()==0;
    std::printf("network_event_reference=%s\n",pass ? "pass" : "not_qualified");
    return pass ? 0 : 7;
}
} // namespace wormhole::public_runtime
