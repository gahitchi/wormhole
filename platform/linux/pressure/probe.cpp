// SPDX-License-Identifier: GPL-3.0-only
#include "pressure.hpp"
#include <iostream>
int main(int argc, char** argv) {
    using namespace wormhole;
    if (argc != 4) {
        std::cerr << "usage: wormhole-pressure RESERVE_BYTES PENDING_BYTES REQUEST_BYTES\n";
        return 2;
    }
    auto reserve=number(argv[1]), pending=number(argv[2]), request=number(argv[3]);
    if (!reserve || !pending || !request) return 2;
    std::ifstream in("/proc/meminfo");
    auto host=available(in);
    auto cg=process_cgroup();
    bool allowed=admit(host,cg,*reserve,*pending,*request);
    auto json=[](std::optional<Bytes> n){return n ? std::to_string(*n) : std::string("null");};
    std::cout << "{\"host_available_bytes\":" << json(host)
              << ",\"visible_cgroup_known\":" << (cg.known?"true":"false")
              << ",\"visible_cgroup_headroom_bytes\":" << json(cg.headroom)
              << ",\"advisory_admit\":" << (allowed?"true":"false") << "}\n";
    return allowed ? 0 : 1;
}
