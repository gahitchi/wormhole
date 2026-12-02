// SPDX-License-Identifier: GPL-3.0-only
// Independent public runtime boundary; no console ABI, authentication,
// entitlement or private interface implementation. One owner/thread per session.
#pragma once
#include <cstdint>
#include <optional>

namespace wormhole::public_runtime {
using Status = std::int32_t;

constexpr bool succeeded(Status status) noexcept { return status >= 0; }

template<class T> struct Observation {
    // No status means the backend was not called. Failed calls retain their
    // exact status but never expose partially initialized output.
    std::optional<Status> status;
    std::optional<T> value;
};

struct NetworkObservation {
    bool initialized = false;
    unsigned level = 0;
};

// Backend must outlive the session and is restricted to public API calls.
// It is not safe to use the same session concurrently.
template<class Backend> class Session final {
public:
    explicit Session(Backend& backend) noexcept : backend_(backend) {}
    ~Session() noexcept { close(); }
    Session(const Session&) = delete;
    Session& operator=(const Session&) = delete;
    Session(Session&&) = delete;
    Session& operator=(Session&&) = delete;

    [[nodiscard]] std::optional<Status> open() noexcept {
        if (active_) return std::nullopt;
        const Status status = backend_.initialize();
        active_ = succeeded(status);
        return status;
    }

    void close() noexcept {
        if (!active_) return;
        active_ = false;
        backend_.uninitialize();
    }

    [[nodiscard]] bool active() const noexcept { return active_; }

    [[nodiscard]] Observation<bool> title_available() noexcept {
        return observe(&Backend::title_available);
    }
    [[nodiscard]] Observation<NetworkObservation> connectivity() noexcept {
        return observe(&Backend::connectivity);
    }
    [[nodiscard]] Observation<bool> user_capacity_available() noexcept {
        return observe(&Backend::user_capacity_available);
    }
    // This vendor API returns bool, not HRESULT. Preserve a genuine false;
    // do not manufacture a success status or conflate false with unavailable.
    [[nodiscard]] std::optional<bool> signout_supported() noexcept {
        if (!active_) return std::nullopt;
        return backend_.signout_supported();
    }

private:
    template<class T>
    Observation<T> observe(Status (Backend::*query)(T&) noexcept) noexcept {
        if (!active_) return {};
        T value{};
        const Status status = (backend_.*query)(value);
        if (!succeeded(status)) return {status, std::nullopt};
        return {status, value};
    }

    Backend& backend_;
    bool active_ = false;
};
} // namespace wormhole::public_runtime
