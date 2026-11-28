#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Prepare a zero-copy shader-input candidate for the bounded provider policy."""
import argparse
import hashlib
import json
from pathlib import Path
from prepare_pipeline_admission import replace

COMPUTE = "runtime/d3d12/src/device/compute.rs"
STREAM = "runtime/d3d12/src/device/stream.rs"

def prepare(engine):
    old = {p: (engine / p).read_text() for p in (COMPUTE, STREAM)}
    s = old[COMPUTE]
    if "crate::big_stack::run_logged_result(" not in s:
        raise ValueError("integrate shared admission first")
    s = replace(s, '    let compile = |shader: &[u8]| {\n        let device = this.native.clone();',
                '''    let compile = |shader: &[u8]| {
        // Bounded mode is synchronous: the guest and translated bytes remain
        // live until the helper joins. Admit before taking owned copies.
        if crate::big_stack::bounded_enabled() {
            return crate::big_stack::PipelineWait::Ready(
                crate::big_stack::run_logged_result(&label, || {
                    borrowed_compile(this.native.clone(), signature.clone(), shader,
                                     desc.NodeMask, desc.Flags)
                })
            );
        }
        let device = this.native.clone();''')
    s = replace(s, '''        let device = this.native.clone();
        let signature = signature.clone();
        let shader = code.to_vec();
        let node_mask = desc.NodeMask;
        let flags = desc.Flags;
        crate::big_stack::run_logged_result(&label, move || {
            owned_compile(device, signature, shader, node_mask, flags)
        })''',
                '''        // Synchronous even under the legacy policy. The scoped helper
        // joins before returning, so copying code into a Vec is unnecessary.
        crate::big_stack::run_logged_result(&label, || {
            borrowed_compile(this.native.clone(), signature.clone(), code,
                             desc.NodeMask, desc.Flags)
        })''')
    s = replace(s, '''fn owned_compile(
    device: ID3D12Device,
    root: Option<ID3D12RootSignature>,
    shader: Vec<u8>,
    node_mask: u32,
    flags: D3D12_PIPELINE_STATE_FLAGS,
) -> windows::core::Result<ID3D12PipelineState> {
    let mut descriptor''',
                '''fn owned_compile(
    device: ID3D12Device,
    root: Option<ID3D12RootSignature>,
    shader: Vec<u8>,
    node_mask: u32,
    flags: D3D12_PIPELINE_STATE_FLAGS,
) -> windows::core::Result<ID3D12PipelineState> {
    borrowed_compile(device, root, &shader, node_mask, flags)
}

// The caller either owns the bytes or waits for the scoped helper to join.
fn borrowed_compile(
    device: ID3D12Device,
    root: Option<ID3D12RootSignature>,
    shader: &[u8],
    node_mask: u32,
    flags: D3D12_PIPELINE_STATE_FLAGS,
) -> windows::core::Result<ID3D12PipelineState> {
    let mut descriptor''')
    t = old[STREAM]
    if "crate::big_stack::run_logged_result(" not in t:
        raise ValueError("integrate shared admission first")
    t = replace(t, '    let initial = if let Some(code) = compute_code {',
                '''    // Bounded mode never detaches. Preserve the complete native stream
    // descriptor instead of reconstructing a compute-only descriptor or
    // cloning its translated shader. Legacy detached behavior is unchanged.
    let initial = if let Some(code) = compute_code.filter(|_| !crate::big_stack::bounded_enabled()) {''')
    return old, {COMPUTE: "// Modified by Wormhole: borrow synchronous shader input.\\n".replace("\\n","\n") + s,
                 STREAM: "// Modified by Wormhole: retain full bounded pipeline stream.\\n".replace("\\n","\n") + t}

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    engine, output = args.engine.resolve(), args.output.resolve()
    if output == engine or engine in output.parents or output.exists():
        parser.error("output must be a new directory outside the engine")
    old, new = prepare(engine)
    output.mkdir(parents=True, mode=0o700)
    receipt = {}
    for p in old:
        receipt[p] = {}
        for folder, source in [("before", old[p]), ("after", new[p])]:
            dest = output / folder / p
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_text(source)
            receipt[p][folder] = hashlib.sha256(source.encode()).hexdigest()
    (output / "manifest.json").write_text(json.dumps(receipt, indent=2)+"\n")
    print("Prepared", len(receipt), "candidate files; no engine files modified.")

if __name__ == "__main__":
    main()
