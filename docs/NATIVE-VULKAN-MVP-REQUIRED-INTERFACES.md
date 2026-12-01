# MVP Step 2B — loader-facing interface reconciliation

The maintainer's read-only static/delay import inventory of one private
AMD64 executable identifies three D3D12 imports:
- D3D12XboxCreateDevice (present; reviewed ordinal 13)
- D3D12ConfigureVirtualMemoryX (missing)
- D3D12SerializeVersionedRootSignature (missing)

Twelve named XMem imports:
XMemAlloc, XMemAllocDefault, XMemAllocatePhysicalPages, XMemFree,
XMemFreeDefault, XMemFreePhysicalPages, XMemGetWorkingSetStatistics,
XMemIsToolsMemAvailable, XMemMapPhysicalPages, XMemMapPhysicalPagesScatter,
XMemTransferMemory, XMemVirtualAlloc.

The accepted actual-provider V02J receipt already established bounded
staged cross-page read, writeback, alias visibility, guard preservation,
retirement and cleanup on physical 10de:28e1 hardware with native revision
759a8a3a579b812109bcea074254cc46d785c24c and actual XMem SHA-256
f261071a6334e593c4c8aad26c191c67b89bb7dc8475a963aea9a6b99afe2f17.
Preserve that identity and reuse the receipt. This does not certify every
allocation/configuration mode used by the title.

The new reconciliation utility checks the exact XMem binary, the 12
required named exports and the reviewed TuxBox backing extensions. It
also reads the two missing D3D12 ordinals from a matching reviewed
55-name reference DLL and collects narrowly scoped source excerpts from
pinned TuxBox commit 6e2c5dab406139014ed3f710151de023519c4265,
tree 2973743849ba6563dbd3772cbcd8ddc889ada884. The reference DLL is
metadata only, not a selected production binary. No input DLL or title
is executed or redistributed.

Do not fabricate a success stub for virtual memory configuration or
serialize a root signature using a guessed Xbox ABI. Reconcile calling
convention, argument structures, side effects, HRESULT and output
ownership before implementing. The existing native root parser supports
RTS0 1.0/1.1 metadata, but the graphics/compute execution profiles remain
bounded; serialization alone does not establish support for all roots.
The missing export implementations and their independent positive and
negative ABI fixtures are the next source task.

The static inventory does not include dynamic symbol lookups, vtable
calls or dependencies of every additional module. No title execution
authorization or gameplay claim. No proprietary inputs or source excerpts
are to be committed to this repository.


## Local dependency receipt and serializer implementation

The maintainer's reconciliation report confirmed all 12 XMem imports
and nine reviewed backing extensions at the previously qualified exact
binary identity. The pinned TuxBox tree matched. Reference DLL metadata
confirmed ConfigureVirtualMemoryX=5 and SerializeVersionedRootSignature=11.
This is import metadata acceptance, not proof of title-side calls.
The reference .def maps the serializer to the ordinary D3D12 CPU-side
serialization API. We therefore expose an explicit adapter at ordinal 11,
resolved from the system32 d3d12.dll with a retained module reference.
There is no PE forwarder or desktop D3D12 static import, no desktop device,
and no graphics fallback. The adapter returns real blobs and HRESULTs
from the standard serializer; it is not an independent serializer.
The Wine CI fixture selects the builtin metadata service explicitly and
checks actual RTS0 1.0/1.1 constants, invalid inputs, COM blob release,
and name/ordinal identity without a host or GPU. Source implementation
is pending CI execution. Native PSO support is still restricted.

The memory configuration excerpt confirms a writable 32-byte record,
flags bit 0, maximum 33 entries, framebuffer-preserve state, and first
successful count=1/preserve=0 outputs start=0x80000000,
end=0x7f8000000 with HRESULT 0x10000000. The excerpt terminates before
the remaining branches and does not include address_limit. Obtain only
the remaining source and address-range helpers before implementing.
Do not claim the memory export works until the native VA paths enforce
the published range and its lifecycle. Keep the accepted GPU profile
and its receipt unchanged.
