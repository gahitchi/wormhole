// SPDX-License-Identifier: GPL-3.0-only
#include "runtime_session.h"
#include <cassert>
#include <cstdio>
#include <type_traits>
using namespace wormhole::public_runtime;

struct FakeBackend {
    unsigned initialized = 0, closed = 0, queries = 0;
    Status init_status = 0, query_status = 0;
    bool signout = false;
    Status initialize() noexcept { ++initialized; return init_status; }
    void uninitialize() noexcept { ++closed; }
    Status title_available(bool& out) noexcept { ++queries; out=true; return query_status; }
    Status connectivity(NetworkObservation& out) noexcept {
        ++queries; out={false, 4}; return query_status;
    }
    Status user_capacity_available(bool& out) noexcept { ++queries; out=true; return query_status; }
    bool signout_supported() noexcept { ++queries; return signout; }
};

int main() {
    static_assert(!std::is_copy_constructible_v<Session<FakeBackend>>);
    static_assert(!std::is_move_constructible_v<Session<FakeBackend>>);
    FakeBackend b;
    {
        Session<FakeBackend> session(b);
        assert(!session.active());
        assert(!session.title_available().status);
        assert(!session.connectivity().value);
        assert(!session.user_capacity_available().status);
        assert(!session.signout_supported());
        session.close();
        assert(b.queries == 0 && b.closed == 0);
        b.init_status = -17;
        assert(session.open() == -17);
        assert(!session.active());
        assert(!session.connectivity().status && b.queries == 0);
        session.close();
        assert(b.closed == 0);
        b.init_status = 0;
        assert(session.open() == 0);
        assert(session.active());
        assert(!session.open());
        assert(b.initialized == 2);
        b.query_status = -39;
        auto failed = session.connectivity();
        assert(failed.status == -39 && !failed.value);
        auto missing = session.title_available();
        assert(missing.status == -39 && !missing.value);
        auto user_failed = session.user_capacity_available();
        assert(user_failed.status == -39 && !user_failed.value);
        b.query_status = 1; // Preserve successful nonzero HRESULT.
        auto ok = session.connectivity();
        assert(ok.status == 1 && ok.value && !ok.value->initialized && ok.value->level == 4);
        assert(session.title_available().value == true);
        assert(session.user_capacity_available().value == true);
        assert(session.signout_supported() == false);
        b.signout = true;
        assert(session.signout_supported() == true);
        session.close();
        session.close();
        assert(b.closed == 1);
        assert(!session.signout_supported());
        assert(session.open() == 0);
    }
    assert(b.initialized == 3 && b.closed == 2);
    std::puts("PUBLIC RUNTIME SESSION PASS ownership=single status=exact failed_outputs=withheld close=idempotent");
}
