# V06I — translated graphics pipeline integration

Xbox device slots 16 and 60 create an explicit root signature and graphics PSO. Direct-list slots 12, 20–22, 25, 34, 40 and 50 record draw state, snapshot pipeline/resource references and submit native Vulkan draws. The native session retains the VkPipeline and layout across submissions. No host D3D12 calls or shader substitution.

The PSO library is a trusted local input, prepared from pinned independent synthetic binary compiler receipts. Root, VS and PS are matched byte-for-byte; unknown inputs fail. The supported root profile is one pixel-visible b0/space0 parameter containing four DWORDs. This is a deliberately bounded contract, not general Xbox root signature packing, FSSM/FSPX parsing, or runtime shader compilation. The shader profile is a fullscreen triangle, no vertex inputs or descriptors, one RGBA8 target, no depth/blend/MSAA, four endpoint float constants. Software and strict hardware SPIR-V profiles remain distinct. Registry contents must be trusted; hash checks are provenance consistency, not a proof of semantic equivalence.

The independent PE guest checks unknown shader rejection, two scissored draws with one pipeline across submissions, retention after external references are released, all 64 RGBA pixels and readback padding. Qualification pending until the new compiler and foundation runs complete. Physical GPU qualification remains separate.

ABI facts checked against TuxBox 6e2c5dab406139014ed3f710151de023519c4265, runtime/d3d12/src/device/{graphics,compute}.rs and runtime/d3d12/src/commands/{graphics,compute}.rs, plus runtime/dxbc/src/rootsig.rs. No title assets.
