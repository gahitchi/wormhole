# V05D6 — scoped stencil and multisample resolve

Pipeline kind 13 captures a nonzero four-bit sample mask. Event 55 accepts a persistent RGBA8 target (mip0/layer0), background and foreground colors, and packed scissor XY/WH. Wire opcode 35 carries the mask. Only exact integral UNORM channel averages are accepted by the independent CPU model.

Native execution creates a four-sample color attachment and D32_SFLOAT_S8_UINT stencil attachment, clears both, replaces stencil on a clipped draw with color writes disabled, then draws a foreground with stencil equality and the selected sample mask. Dynamic rendering resolves the color attachment to the persistent single-sample target. Two recorded resolves test two masks and scissors across batches with guarded readback. Transient allocations count against native allocation and heap budgets. Formats and sample counts are checked. No arbitrary persistent multisample image, separate stencil readback, complete guest PSO state, or title integration claim.

The CI software mesh attempt on LLVM 20.1.2 aborts in the driver compiler (Cannot emit physreg copy instruction). A narrowly matched blocked receipt preserves this diagnostic; it is not mesh execution qualification. The strict physical gate cannot use that exception.

Software execution initially showed one painted sample in four pixels outside an offset stencil rectangle. Keep exact pixel comparison and native scissor; the stencil-only writer now also checks fragment coordinates before stencil operations. This is a conservative boundary guard, not a proof of arbitrary hardware scissor behavior.
