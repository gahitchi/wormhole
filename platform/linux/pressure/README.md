# Linux memory admission prototype

Standalone GPL-3.0-only C++20 prototype for host-side admission decisions. Reads MemAvailable and the minimum visible cgroup-v2 headroom across the process's ancestors, subtracts a configured reserve and pending commitments, and rejects requests exceeding the remainder. The arithmetic decision performs no heap allocation. Sampling uses file I/O and allocations; perform it on a monitoring/control path, not per draw or dispatch.

Build and test on Linux:

```sh
g++ -std=c++20 -O2 -Wall -Wextra -Werror -pedantic test.cpp -o /tmp/wormhole-pressure-test
/tmp/wormhole-pressure-test
g++ -std=c++20 -O2 -Wall -Wextra -Werror -pedantic probe.cpp -o /tmp/wormhole-pressure
/tmp/wormhole-pressure 536870912 0 134217728
```

All inputs are bytes. Exit 0: advisory allow; 1: deny/unknown; 2: invalid CLI. A null cgroup headroom with known=true means no finite limit was observed. Unknown constraints cause denial. No allocation is reserved or guaranteed.

Verification: GCC 14.2.0, Linux x86-64 container; compiled with warnings as errors; parser and synthetic hierarchy tests, 160,000 admission combinations, overflow control and live procfs/cgroup smoke test passed.

Limitations: conventional cgroup-v2 mount only; missing root controller files cause unknown (including some normal Arch setups); hidden ancestors, concurrent memory changes, cgroup memory.high, swap, GPU memory budgets and asynchronous reservation ownership are not implemented. No runtime integration, Arch or GPU test, or performance claim. Next: handle standard controller-less root, build a synchronized reservation owner and expose a Rust-compatible boundary. No proprietary inputs.
