// SPDX-License-Identifier: GPL-3.0-only
// Observe the documented public XUser notification lifetime only.
// No account acquisition, sign-in, privileges, identifiers or entitlements.
#pragma once
#include <windows.h>
#include <XUser.h>
#include <XTaskQueue.h>
#include <atomic>
#include <cstdio>

namespace wormhole::public_runtime {
inline void CALLBACK record_user_change(void* context, XUserLocalId,
                                       XUserChangeEvent) noexcept {
    static_cast<std::atomic<unsigned>*>(context)->fetch_add(1,std::memory_order_relaxed);
}

inline int user_events_probe() noexcept {
    XTaskQueueHandle queue = nullptr;
    const HRESULT create = XTaskQueueCreate(XTaskQueueDispatchMode::Manual,
                                           XTaskQueueDispatchMode::Manual,&queue);
    std::printf("user_event_queue_create=0x%08lx\n",static_cast<unsigned long>(create));
    if (FAILED(create)) return 8;
    static std::atomic<unsigned> received{0};
    XTaskQueueRegistrationToken token{};
    const HRESULT status = XUserRegisterForChangeEvent(queue,&received,record_user_change,&token);
    std::printf("user_event_register=0x%08lx\n",static_cast<unsigned long>(status));
    bool removed=false,quiet=false;
    if (SUCCEEDED(status)) {
        // No users have been added to this independent process. No event
        // delivery is expected; zero events is not a test of sign-in.
        for (unsigned i=0;i<32;++i) {
            XTaskQueueDispatch(queue,XTaskQueuePort::Work,0);
            XTaskQueueDispatch(queue,XTaskQueuePort::Completion,0);
        }
        removed=XUserUnregisterForChangeEvent(token,true);
        if (removed) {
            const unsigned before=received.load();
            for (unsigned i=0;i<32;++i) {
                XTaskQueueDispatch(queue,XTaskQueuePort::Work,0);
                XTaskQueueDispatch(queue,XTaskQueuePort::Completion,0);
            }
            quiet=before==received.load();
        }
    }
    XTaskQueueCloseHandle(queue);
    const bool no_events=received.load()==0;
    std::printf("user_event_unregister_completed=%u\nuser_event_post_unregister_quiet=%u\nuser_event_none_observed=%u\n",
        static_cast<unsigned>(removed),static_cast<unsigned>(quiet),static_cast<unsigned>(no_events));
    const bool pass=SUCCEEDED(status)&&removed&&quiet&&no_events;
    std::printf("user_event_reference=%s\n",pass?"pass":"not_qualified");
    return pass?0:9;
}
} // namespace wormhole::public_runtime
