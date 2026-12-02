# Local parallel compute-cache preparation

This optional tool populates the same private content-addressed cache as
`compile_runtime_compute.py`. It does not change the guest ABI, capture
title shaders, generate graphics PSOs, or schedule GPU work. A successful
run is a compiler preparation result, not a title or hardware acceptance.

## Inputs

Use a private local directory containing only explicitly selected, authorized
compute inputs. The input must be the same raw ISA bytes (or supported XDAT
container) and user-data profile that the runtime compiler bridge receives.
Do not place proprietary shader data, manifests or cache output in the
repository or hosted CI artifacts.

Example manifest (names are placeholders, not supplied shaders):

```json
{
  "schema": 1,
  "jobs": [
    {"code": "compute-a.bin"},
    {"code": "compute-b.bin", "user_sgprs": 5, "root_kinds": "----c"}
  ]
}
```

For supported XDAT containers, specify `"xdat": true` and supply the
existing qualified local helper via `--xdat-helper`. Inline XDAT profiles
remain unsupported. Only use `--software-integer` for the reviewed software
Vulkan test profile, never to substitute for the strict hardware profile.

## Execution

From the same Wormhole revision and Python/tool environment as the intended
runtime:

```bash
python3 tools/native-vulkan/prewarm_compute_cache.py \
  --manifest "$HOME/private-shaders/manifest.json" \
  --source "$WORMHOLE_NATIVE_COMPUTE_JIT_SOURCE" \
  --cache "$WORMHOLE_NATIVE_SHADER_CACHE" \
  --workers 2
```

The cache and source paths must be absolute. The cache must be owned by the
current user with no group/other access. Use one worker for constrained
memory, two by default, or at most four after measuring available memory.
The tool caps the manifest at 1 MiB, individual inputs at 1 MiB, job count
at 1024 and aggregate inputs at 64 MiB. Duplicate requests are removed only
on full byte and profile equality. Each worker uses the existing runtime
bridge and its exact cache identity, validation, atomic package publication
and per-key locks. The runtime validates cache hits again.

The JSON result contains aggregate timings and failed indices in the
deduplicated job order. Failed jobs produce a nonzero exit; successful
packages may remain in the cache. A package can be published by the bridge
before its additional per-root reflection check rejects the request; the
runtime still rejects that incompatible root profile on every use. The tool
does not claim that every cache entry is usable for every root layout.

## Qualification

Portable tests use synthetic inputs and a fake bridge to verify bounded
concurrency, exact arguments, input validation, timeout handling and failure
reporting. The existing cache tests separately exercise the bridge's real
validation control flow with mocked compiler tools. Genuine pinned compiler
throughput, CPU/RAM consumption and warm title startup need local measurement.
No speculative title prefetch or concurrent live GPU submission is enabled.
