// SPDX-License-Identifier: GPL-3.0-only
#pragma once
#include <algorithm>
#include <charconv>
#include <cstdint>
#include <filesystem>
#include <fstream>
#include <limits>
#include <optional>
#include <sstream>
#include <string>
#include <string_view>

namespace wormhole {
using Bytes = std::uint64_t;
namespace fs = std::filesystem;
inline std::optional<Bytes> number(std::string_view s) {
    Bytes n{};
    auto [end, ec] = std::from_chars(s.data(), s.data() + s.size(), n);
    if (ec != std::errc{} || end != s.data() + s.size()) return {};
    return n;
}
inline std::optional<Bytes> available(std::istream& in) {
    std::string line;
    std::optional<Bytes> result;
    while (std::getline(in, line)) {
        if (!line.starts_with("MemAvailable:")) continue;
        std::istringstream row(line.substr(13));
        std::string value, unit, extra;
        if (result || !(row >> value >> unit) || unit != "kB" || row >> extra) return {};
        auto n = number(value);
        if (!n || *n > std::numeric_limits<Bytes>::max()/1024) return {};
        result = *n * 1024;
    }
    return result;
}
inline std::optional<std::string> token(const fs::path& path) {
    std::ifstream in(path);
    std::string s, extra;
    if (!(in >> s) || in >> extra) return {};
    return s;
}
// Only the conventional cgroup-v2 root mount is supported. Hidden parent
// constraints outside the visible namespace cannot be inferred.
inline bool conventional_mount(std::istream& in) {
    std::string line;
    while (std::getline(in, line)) {
        auto split = line.find(" - ");
        if (split == std::string::npos) continue;
        std::istringstream left(line.substr(0,split)), right(line.substr(split+3));
        std::string id,parent,device,root,mount,type;
        if (left >> id >> parent >> device >> root >> mount && right >> type &&
            root == "/" && mount == "/sys/fs/cgroup" && type == "cgroup2") return true;
    }
    return false;
}
struct Bound { bool known = false; std::optional<Bytes> headroom; };
inline Bound cgroup_headroom(const fs::path& root, std::string_view group) {
    if (group.empty() || group.front() != '/') return {};
    fs::path relative = fs::path(group).relative_path();
    for (const auto& part : relative) if (part == "." || part == "..") return {};
    auto path = root / relative;
    std::optional<Bytes> minimum;
    for (;;) {
        auto limit = token(path / "memory.max");
        auto current = token(path / "memory.current");
        // Root may lack memory controller files; no claim of completeness.
        if (!limit || !current) return {};
        auto used = number(*current);
        if (!used) return {};
        if (*limit != "max") {
            auto cap = number(*limit);
            if (!cap) return {};
            auto free = *cap > *used ? *cap - *used : 0;
            minimum = minimum ? std::min(*minimum, free) : free;
        }
        if (path == root || path == root / "") break;
        path = path.parent_path();
        if (path.empty()) return {};
    }
    return {true, minimum};
}
inline Bound process_cgroup() {
    std::ifstream mounts("/proc/self/mountinfo");
    if (!conventional_mount(mounts)) return {};
    std::ifstream in("/proc/self/cgroup");
    std::string line;
    while (std::getline(in, line)) if (line.starts_with("0::"))
        return cgroup_headroom("/sys/fs/cgroup", std::string_view(line).substr(3));
    return {};
}
// Pure advisory policy: pending reservations are not yet in measured usage.
// A successful decision does not reserve RAM or guarantee a future allocation.
inline bool admit(std::optional<Bytes> host, Bound cgroup, Bytes reserve,
                  Bytes pending, Bytes request) {
    if (!host || !cgroup.known || request == 0) return false;
    Bytes free = cgroup.headroom ? std::min(*host,*cgroup.headroom) : *host;
    if (reserve > free) return false;
    free -= reserve;
    return pending <= free && request <= free - pending;
}
} // namespace wormhole
