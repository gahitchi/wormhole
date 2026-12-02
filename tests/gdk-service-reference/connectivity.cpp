// SPDX-License-Identifier: GPL-3.0-only
// Independent public-SDK connectivity probe. No replacement providers,
// private interface IDs, account acquisition, or title-specific code.
#include <windows.h>
#include <XGameRuntime.h>
#include <XNetworking.h>
#include <XGame.h>
#include "vendor_runtime_backend.h"
#include "vendor_network_events.h"
#include "vendor_user_events.h"
#include <cstdint>
#include <XTaskQueue.h>
#include <cstdio>
#include <cstring>

namespace {
struct CallbackState {
    unsigned called = 0;
    unsigned canceled = 0;
};

void CALLBACK count_callback(void* context, bool canceled) noexcept
{
    auto& state = *static_cast<CallbackState*>(context);
    ++state.called;
    if (canceled) ++state.canceled;
}

void CALLBACK terminated_callback(void* context) noexcept
{
    *static_cast<bool*>(context) = true;
}

bool report_hr(const char* operation, HRESULT hr)
{
    std::printf("%s=0x%08lx\n", operation, static_cast<unsigned long>(hr));
    return SUCCEEDED(hr);
}

// All ports are Manual. Callback contexts outlive the queue and are pumped
// by this thread only. Termination has a bounded observation deadline.
bool drain_and_close(XTaskQueueHandle queue, bool& terminated)
{
    if (!queue) return true;
    if (!report_hr("queue_terminate", XTaskQueueTerminate(queue, false, &terminated, terminated_callback))) {
        XTaskQueueCloseHandle(queue);
        return false;
    }
    const ULONGLONG start = GetTickCount64();
    while (!terminated && GetTickCount64() - start < 2000) {
        const bool work = XTaskQueueDispatch(queue, XTaskQueuePort::Work, 0);
        const bool completion = XTaskQueueDispatch(queue, XTaskQueuePort::Completion, 0);
        if (!work && !completion) Sleep(1);
    }
    XTaskQueueCloseHandle(queue);
    return terminated;
}

int task_queue_probe()
{
    XTaskQueueHandle parent = nullptr;
    XTaskQueueHandle composite = nullptr;
    XTaskQueuePortHandle work = nullptr;
    XTaskQueuePortHandle completion = nullptr;
    // Static storage also covers unexpected termination failures.
    static CallbackState work_state{}, completion_state{}, pending_state{};
    static bool child_terminated = false, parent_terminated = false;
    bool correct = false;
    do {
        if (!report_hr("queue_create", XTaskQueueCreate(XTaskQueueDispatchMode::Manual,
                           XTaskQueueDispatchMode::Manual, &parent))) break;
        if (!report_hr("queue_get_work_port", XTaskQueueGetPort(parent, XTaskQueuePort::Work, &work))) break;
        if (!report_hr("queue_get_completion_port", XTaskQueueGetPort(parent, XTaskQueuePort::Completion, &completion))) break;
        if (!report_hr("queue_create_composite", XTaskQueueCreateComposite(work, completion, &composite))) break;
        if (!report_hr("queue_submit_work", XTaskQueueSubmitCallback(composite, XTaskQueuePort::Work, &work_state, count_callback))) break;
        if (!report_hr("queue_submit_completion", XTaskQueueSubmitCallback(composite, XTaskQueuePort::Completion, &completion_state, count_callback))) break;
        const bool deferred = work_state.called == 0 && completion_state.called == 0;
        const bool work_dispatch = XTaskQueueDispatch(parent, XTaskQueuePort::Work, 0);
        const bool separated = work_state.called == 1 && completion_state.called == 0;
        const bool completion_dispatch = XTaskQueueDispatch(parent, XTaskQueuePort::Completion, 0);
        correct = deferred && work_dispatch && separated && completion_dispatch &&
                  completion_state.called == 1 && work_state.canceled == 0 &&
                  completion_state.canceled == 0;
        if (!report_hr("queue_submit_pending", XTaskQueueSubmitCallback(composite, XTaskQueuePort::Work, &pending_state, count_callback))) correct = false;
    } while (false);
    const bool child_drained = drain_and_close(composite, child_terminated);
    const bool parent_drained = drain_and_close(parent, parent_terminated);
    std::printf("queue_work_callbacks=%u\nqueue_completion_callbacks=%u\nqueue_pending_callbacks=%u\nqueue_pending_canceled=%u\n",
                work_state.called, completion_state.called, pending_state.called, pending_state.canceled);
    std::printf("queue_child_terminated=%u\nqueue_parent_terminated=%u\n",
                static_cast<unsigned>(child_terminated), static_cast<unsigned>(parent_terminated));
    correct = correct && child_drained && parent_drained && pending_state.called == 1 && pending_state.canceled == 1;
    std::printf("task_queue_reference=%s\n", correct ? "pass" : "not_qualified");
    return correct ? 0 : 4;
}

using VendorSession = wormhole::public_runtime::Session<wormhole::public_runtime::VendorBackend>;

int user_capability_probe(VendorSession& session)
{
    // Query only capabilities. Never acquire a user or read an identifier.
    const auto capacity = session.user_capacity_available();
    const auto signout = session.signout_supported();
    if (!capacity.status || !signout) return 65;
    const HRESULT hr = static_cast<HRESULT>(*capacity.status);
    report_hr("user_max_query", hr);
    std::printf("user_max_available=%u\n", static_cast<unsigned>(capacity.value.value_or(false)));
    std::printf("user_signout_supported=%u\n", static_cast<unsigned>(*signout));
    return SUCCEEDED(hr) ? 0 : 5;
}

// Closed set of previously qualified public controls. The connectivity and
// metadata observations remain available through their separate diagnostic
// mode; they are not admitted to this positive integration control.
enum class QualifiedControl { task_queue, user_capabilities, user_event_lifecycle };

int dispatch_qualified(VendorSession& session, QualifiedControl control)
{
    if (!session.active()) return 65;
    switch (control) {
    case QualifiedControl::task_queue: return task_queue_probe();
    case QualifiedControl::user_capabilities: return user_capability_probe(session);
    case QualifiedControl::user_event_lifecycle: return wormhole::public_runtime::user_events_probe();
    }
    return 64;
}

int combined_controls_probe(VendorSession& session)
{
    // All operations share one genuine initialized runtime. Stop immediately
    // on a regression; no fallback or manufactured vendor result.
    const int queue = dispatch_qualified(session, QualifiedControl::task_queue);
    std::printf("combined_queue_exit=%d\n", queue);
    if (queue != 0) return 10;
    const int user = dispatch_qualified(session, QualifiedControl::user_capabilities);
    std::printf("combined_user_exit=%d\n", user);
    if (user != 0) return 11;
    const int events = dispatch_qualified(session, QualifiedControl::user_event_lifecycle);
    std::printf("combined_user_events_exit=%d\n", events);
    if (events != 0) return 12;
    session.close();
    const bool closed = !session.active();
    const bool rejected = dispatch_qualified(session, QualifiedControl::user_capabilities) == 65;
    std::printf("combined_session_closed=%u\ncombined_closed_dispatch_rejected=%u\n",
                static_cast<unsigned>(closed), static_cast<unsigned>(rejected));
    const bool pass = closed && rejected;
    std::printf("combined_reference=%s\n", pass ? "pass" : "not_qualified");
    return pass ? 0 : 13;
}
}

int main(int argc, char** argv)
{
    const bool queue_mode = argc == 2 && std::strcmp(argv[1], "--task-queue") == 0;
    const bool user_mode = argc == 2 && std::strcmp(argv[1], "--user-capabilities") == 0;
    const bool event_mode = argc == 2 && std::strcmp(argv[1], "--network-events") == 0;
    const bool user_event_mode = argc == 2 && std::strcmp(argv[1], "--user-events") == 0;
    const bool combined_mode = argc == 2 && std::strcmp(argv[1], "--qualified-controls") == 0;
    if (argc != 1 && !queue_mode && !user_mode && !event_mode && !user_event_mode && !combined_mode) return 64;
    wormhole::public_runtime::VendorBackend backend;
    wormhole::public_runtime::Session session(backend);
    const auto init_result = session.open();
    if (!init_result) return 65;
    const HRESULT init = static_cast<HRESULT>(*init_result);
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

    if (queue_mode) return task_queue_probe();
    if (event_mode) return wormhole::public_runtime::network_events_probe();
    if (user_event_mode) return wormhole::public_runtime::user_events_probe();
    if (user_mode) return user_capability_probe(session);
    if (combined_mode) return combined_controls_probe(session);

    // Observe the public metadata contract without printing the identifier.
    const auto title = session.title_available();
    if (!title.status) return 65;
    const HRESULT metadata = static_cast<HRESULT>(*title.status);
    report_hr("title_id_query", metadata);
    std::printf("title_id_available=%u\n", static_cast<unsigned>(title.value.value_or(false)));

    const auto network = session.connectivity();
    if (!network.status) return 65;
    const HRESULT result = static_cast<HRESULT>(*network.status);
    std::printf("connectivity_query=0x%08lx\n", static_cast<unsigned long>(result));
    if (FAILED(result)) {
        return 3;
    }
    if (!network.value) return 65;
    std::printf("network_initialized=%u\n", static_cast<unsigned>(network.value->initialized));
    std::printf("connectivity_level_hint=%u\n", network.value->level);
    std::printf("endpoint_reachability=not_tested\n");
    std::printf("identity_and_entitlements=not_tested\n");
    // A successful query does not mean the network is ready or connected.
    return 0;
}
