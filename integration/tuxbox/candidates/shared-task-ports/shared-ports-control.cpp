// SPDX-License-Identifier: GPL-3.0-only
// Independent control for the existing runtime threading interface.
// No title configuration, identity, package, or entitlement calls.
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <cstdio>

extern "C" {
__declspec(dllimport) HRESULT WINAPI InitializeApiImpl(UINT, UINT);
__declspec(dllimport) void WINAPI UninitializeApiImpl();
__declspec(dllimport) HRESULT WINAPI QueryApiImpl(const GUID*, const GUID*, void**);
}

static const GUID threading{0x073b7dcb, 0x1fcf, 0x4030,
    {0x94, 0xbe, 0xe3, 0xc9, 0xeb, 0x62, 0x34, 0x28}};
using Handle = UINT_PTR;
using Action = void(WINAPI*)(void*, bool);
using Finished = void(WINAPI*)(void*);
using Create = HRESULT(WINAPI*)(void*, UINT, UINT, Handle*);
using Composite = HRESULT(WINAPI*)(void*, Handle, Handle, Handle*);
using GetPort = HRESULT(WINAPI*)(void*, Handle, UINT, Handle*);
using Dispatch = bool(WINAPI*)(void*, Handle, UINT, UINT);
using Close = void(WINAPI*)(void*, Handle);
using Submit = HRESULT(WINAPI*)(void*, Handle, UINT, UINT, void*, Action);
using Terminate = HRESULT(WINAPI*)(void*, Handle, bool, void*, Finished);
using Ref = ULONG(WINAPI*)(void*);

template<class F> static F method(void* object, UINT slot) {
    return reinterpret_cast<F>((*static_cast<void***>(object))[slot]);
}

struct Trace {
    unsigned events[16]{};
    unsigned size{};
    void append(unsigned event) {
        if (size < 16) events[size] = event;
        ++size;
    }
};
struct Work {
    Trace* trace;
    unsigned event;
};

static void WINAPI run(void* context, bool canceled) {
    const auto& work = *static_cast<const Work*>(context);
    work.trace->append(work.event + (canceled ? 100u : 0u));
}

static void WINAPI finished(void* context) {
    static_cast<Trace*>(context)->append(200);
}

#define CHECK(x) do { if (!(x)) { \
    std::fprintf(stderr, "shared port control failed at line %d\n", __LINE__); \
    return 1; \
} } while (0)

int main() {
    CHECK(SUCCEEDED(InitializeApiImpl(10003, 7032)));
    void* obj{};
    CHECK(SUCCEEDED(QueryApiImpl(&threading, &threading, &obj)) && obj);
    const auto create = method<Create>(obj, 12);
    const auto composite = method<Composite>(obj, 13);
    const auto get_port = method<GetPort>(obj, 14);
    const auto dispatch = method<Dispatch>(obj, 16);
    const auto close = method<Close>(obj, 17);
    const auto submit = method<Submit>(obj, 19);
    const auto terminate = method<Terminate>(obj, 22);

    Handle a{}, b{}, c{}, work{}, completion{}, actual{};
    CHECK(SUCCEEDED(create(obj, 0, 0, &a)) && a);
    CHECK(SUCCEEDED(create(obj, 0, 0, &b)) && b);
    CHECK(SUCCEEDED(get_port(obj, a, 0, &work)) && work);
    CHECK(SUCCEEDED(get_port(obj, b, 1, &completion)) && completion);
    CHECK(work != completion);
    CHECK(SUCCEEDED(composite(obj, work, completion, &c)) && c && c != a && c != b);
    CHECK(SUCCEEDED(get_port(obj, c, 0, &actual)) && actual == work);
    CHECK(SUCCEEDED(get_port(obj, c, 1, &actual)) && actual == completion);

    Trace trace{};
    Work parent{&trace, 1}, child_work{&trace, 2}, child_completion{&trace, 3};
    CHECK(SUCCEEDED(submit(obj, a, 0, 0, &parent, run)));
    CHECK(SUCCEEDED(submit(obj, c, 0, 60000, &child_work, run)));
    CHECK(SUCCEEDED(submit(obj, c, 1, 0, &child_completion, run)));
    CHECK(SUCCEEDED(terminate(obj, c, false, &trace, finished)));
    CHECK(!dispatch(obj, b, 1, 0));
    CHECK(dispatch(obj, a, 0, 0) && trace.size == 1 && trace.events[0] == 1);
    CHECK(dispatch(obj, a, 0, 0) && trace.size == 2 && trace.events[1] == 102);
    CHECK(dispatch(obj, b, 1, 0) && trace.size == 3 && trace.events[2] == 103);
    CHECK(dispatch(obj, b, 1, 0) && trace.size == 4 && trace.events[3] == 200);
    CHECK(!dispatch(obj, c, 1, 0));
    CHECK(submit(obj, c, 0, 0, &child_work, run) == E_ABORT);
    CHECK(SUCCEEDED(submit(obj, a, 0, 0, &parent, run)));
    CHECK(SUCCEEDED(submit(obj, b, 1, 0, &parent, run)));
    CHECK(dispatch(obj, a, 0, 0) && trace.events[4] == 1);
    CHECK(dispatch(obj, b, 1, 0) && trace.size == 6 && trace.events[5] == 1);
    close(obj, c);
    close(obj, b);

    Handle same{}, nested{};
    CHECK(SUCCEEDED(composite(obj, work, work, &same)) && same);
    close(obj, a);
    CHECK(SUCCEEDED(get_port(obj, same, 1, &actual)) && actual == work);
    CHECK(SUCCEEDED(composite(obj, actual, actual, &nested)) && nested);
    close(obj, same);
    trace.size = 0;
    CHECK(SUCCEEDED(submit(obj, nested, 1, 0, &child_completion, run)));
    CHECK(SUCCEEDED(submit(obj, nested, 0, 0, &child_work, run)));
    CHECK(SUCCEEDED(terminate(obj, nested, false, &trace, finished)));
    CHECK(dispatch(obj, nested, 1, 0) && trace.size == 1 && trace.events[0] == 102);
    CHECK(dispatch(obj, nested, 0, 0) && trace.size == 2 && trace.events[1] == 103);
    CHECK(dispatch(obj, nested, 1, 0) && trace.size == 3 && trace.events[2] == 200);
    CHECK(!dispatch(obj, nested, 0, 0));
    close(obj, nested);
    actual = 1;
    CHECK(FAILED(composite(obj, work, work, &actual)) && !actual);
    method<Ref>(obj, 2)(obj);
    UninitializeApiImpl();
    std::puts("SHARED TASK PORT DLL PASS routing=exact cancellation=isolated nested=retained stale=rejected");
    return 0;
}
