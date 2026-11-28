// SPDX-License-Identifier: GPL-3.0-only
#include "pressure.hpp"
#include <cassert>
#include <iostream>
#include <cstdlib>
int main() {
    using namespace wormhole;
    std::istringstream good("MemTotal: 20 kB\nMemAvailable: 10 kB\n");
    assert(available(good)==10240);
    for(auto s:{"MemAvailable: -1 kB", "MemAvailable: 18446744073709551615 kB", "MemAvailable: 2 MB", "MemAvailable: 2 kB extra", "MemAvailable: 1 kB\nMemAvailable: 2 kB"}) {
        std::istringstream bad(s); assert(!available(bad));
    }
    char path[]="/tmp/wormhole-pressure-XXXXXX";
    assert(mkdtemp(path));
    fs::path root(path); fs::create_directories(root/"a/b");
    auto write=[](fs::path p,const char* s){std::ofstream(p)<<s;};
    write(root/"memory.max","100"); write(root/"memory.current","70");
    write(root/"a/memory.max","80"); write(root/"a/memory.current","10");
    write(root/"a/b/memory.max","max"); write(root/"a/b/memory.current","5");
    auto b=cgroup_headroom(root,"/a/b"); assert(b.known && b.headroom==30);
    assert(admit(100,b,10,5,15)); assert(!admit(100,b,10,5,16));
    assert(!admit(100,{},0,0,1)); assert(!admit({},b,0,0,1));
    assert(!cgroup_headroom(root,"/a/../b").known);
    write(root/"a/memory.current","90"); assert(cgroup_headroom(root,"/a/b").headroom==0);
    fs::remove(root/"a/memory.current"); assert(!cgroup_headroom(root,"/a/b").known);
    fs::remove_all(root);
    std::istringstream mount("1 2 0:3 / /sys/fs/cgroup ro - cgroup2 cgroup rw\n"); assert(conventional_mount(mount));
    for(Bytes h=0;h<20;++h)for(Bytes r=0;r<20;++r)for(Bytes p=0;p<20;++p)for(Bytes q=0;q<20;++q)
        assert(admit(h,{true,{}},r,p,q)==(q>0 && r+p+q<=h));
    assert(!admit(UINT64_MAX,{true,{}},UINT64_MAX,1,1));
    std::cout<<"PASS: parsers, ancestor limits, missing/invalid inputs, 160000 admission combinations\n";
}
