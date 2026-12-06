# TuxBox reference parity

Keep the native Vulkan engine and reference backend independent at process
level. No COM pointer, descriptor, pipeline, memory or shader-cache handle may
cross backend boundaries. The native engine remains the primary development
target; the reference backend is the existing alternative for local play tests.

The documented world-loading reference is TuxBox
6e2c5dab406139014ed3f710151de023519c4265. The recorded result was opening-world
rendering followed by a GPU fault, not sustained playability. The reference
runner uses existing local authorized checkouts only. No upstream source is
downloaded, imported, or republished by this change.

Run integration/tuxbox/reference_play.py without options to inventory complete
locally staged provider/source pairs. Supply --source and --package to select
a pair if there is ambiguity, and --prefix to choose an existing reference
prefix. --launch runs the selected backend offline. --prepare-only prepares
its existing caches instead. It refuses to modify the original package or
replace DLLs, checks all eleven staged provider hashes, checks the executable
identity, records the source revision, and bounds shader/large-pipeline
concurrency for a memory-constrained laptop. This is a separate backend launch,
not a native Vulkan admission or a guarantee of reference gameplay.

Native parity gates remain: shader argument ABI routing, generic compressed
and linear image execution, coherent addressed resources, queue scheduling,
descriptor writes, first real retail draw, presentation and sustained gameplay.
Port backend-independent contracts only after provenance review; preserve
TuxBox's notices for any authorized source imports.
