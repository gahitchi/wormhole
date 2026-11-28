#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Review-only bounded idle readback, scratch retention and PSO ownership port."""
import argparse
import hashlib
import json
from pathlib import Path
from prepare_pipeline_admission import replace

D = "runtime/d3d12/src/"
P = D + "device/placement.rs"
W = D + "device/placement/writeback.rs"
Q = D + "device/placement/publication.rs"
U = D + "device/placement/upload.rs"
S = D + "device/placement/spares.rs"
C = D + "proxy.rs"
G = D + "diagnostics.rs"

def prepare(engine):
    old={}
    for path in (P,W,Q,U,C,G):
        src=engine/path
        if not src.is_file() or src.is_symlink():
            raise ValueError(f"expected regular source {path}")
        old[path]=src.read_bytes().decode()
    if (engine/S).exists() or (engine/S).is_symlink():
        raise ValueError("readback spares source already exists")
    old[S]=None
    p=replace(old[P],"mod publication;","mod publication;\npub(crate) mod spares;")
    p=replace(p,"writeback::Readback::record(&device.native, unsafe { queue.GetDesc() }.Type, writes)?;",
              "writeback::Readback::record(&device.native, unsafe { queue.GetDesc() }.Type, writes, &worker.spares)?;")
    w=old[W]
    if "state.previous[level] = None;" not in w or "use super::{Digest, Texture, committed, lock};" not in w:
        raise ValueError("apply the compact texture digest port first")
    w=replace(w,"    buffer: ID3D12Resource,\n    size: usize,",
              "    buffer: ID3D12Resource,\n    spares: Arc<super::spares::Spares<ID3D12Resource>>,\n    _flight: super::spares::Flight,\n    size: usize,")
    w=replace(w,"        writers: &[Arc<Texture>],\n    ) -> Result<Self> {",
              "        writers: &[Arc<Texture>],\n        spares: &Arc<super::spares::Spares<ID3D12Resource>>,\n    ) -> Result<Self> {")
    w=replace(w,'''        let buffer = committed(
            device,
            D3D12_HEAP_TYPE_READBACK,
            &desc,
            D3D12_RESOURCE_STATE_COPY_DEST,
            None,
        )?;''',
              '''        let (buffer, reused) = match spares.take(total, std::time::Instant::now()) {
            Some(buffer) => (buffer, true),
            None => (committed(
                device,
                D3D12_HEAP_TYPE_READBACK,
                &desc,
                D3D12_RESOURCE_STATE_COPY_DEST,
                None,
            )?, false),
        };''')
    w=replace(w,"        unsafe { list.Close()? };\n        Ok(Self {",
              '''        unsafe { list.Close()? };
        if reused {
            static FIRST_REUSE: std::sync::Once = std::sync::Once::new();
            crate::diagnostics::log_once(&FIRST_REUSE, || "WORMHOLE_READBACK_REUSE: completed buffer reused".into());
        }
        Ok(Self {''')
    w=replace(w,"            buffer,\n            size,\n            textures,",
              '''            buffer,
            spares: spares.clone(),
            _flight: super::spares::Flight::new(total, reused, crate::diagnostics::memory::enabled()),
            size,
            textures,''')
    w=replace(w,'''        unsafe { self.buffer.Unmap(0, Some(&D3D12_RANGE::default())) };
        result''',
              '''        unsafe { self.buffer.Unmap(0, Some(&D3D12_RANGE::default())) };
        // complete is called only after the native fence. Error paths
        // discard the buffer rather than caching a failed publication.
        if result.is_ok() {
            self.spares.put(self.buffer, self.size as u64, std::time::Instant::now());
        }
        result''')
    q=old[Q]
    q=replace(q,"    pub(super) published: ID3D12Fence,\n    sender:",
              "    pub(super) published: ID3D12Fence,\n    pub(super) spares: Arc<super::spares::Spares<ID3D12Resource>>,\n    sender:")
    q=replace(q,"        let (sender, jobs) = mpsc::channel::<Job>();",
              '''        let (sender, jobs) = mpsc::channel::<Job>();
        let spares = Arc::<super::spares::Spares<ID3D12Resource>>::default();
        let idle = spares.clone();''')
    q=replace(q,"                for job in jobs {",
              '''                loop {
                    idle.expire(std::time::Instant::now());
                    let job = match idle.remaining(std::time::Instant::now()) {
                        Some(wait) => match jobs.recv_timeout(wait) {
                            Ok(job) => job,
                            Err(mpsc::RecvTimeoutError::Timeout) => continue,
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        },
                        None => match jobs.recv() {
                            Ok(job) => job,
                            Err(_) => break,
                        },
                    };''')
    q=replace(q,"Worker { published, sender }","Worker { published, spares, sender }")
    # This releases oversized CPU scratch even on a failed texture read,
    # before the new upload allocation; all Change payloads own their bytes.
    u=old[U]
    if "state.previous[change.level] = Some(change.digest);" not in u:
        raise ValueError("apply compact digest upload port first")
    u=replace(u,'''        let mut changes = Vec::new();
        for texture in textures {
            texture.changed(&mut changes, &mut self.scratch)?;
        }''',
              '''        let mut changes = Vec::new();
        let mut scratch = std::mem::take(&mut self.scratch);
        let result = textures.iter().try_for_each(|texture| texture.changed(&mut changes, &mut scratch));
        // Retain small frequently used scratch, not the largest mip ever seen.
        if scratch.capacity() <= (16 << 20) {
            self.scratch = scratch;
        } else {
            drop(scratch);
        }
        result?;''')
    c=old[C]
    c=replace(c,'''    unsafe {
        object.write(Proxy {''',
              '''    // Charge before publishing the guest pointer. Final Release owns
    // the corresponding decrement. This is proxy storage, not driver PSO RAM.
    if interfaces.contains(&windows::Win32::Graphics::Direct3D12::ID3D12PipelineState::IID) {
        crate::diagnostics::memory::PIPELINE_PROXY.acquire(Layout::new::<Proxy<N, S>>().size() as u64);
    }
    unsafe {
        object.write(Proxy {''')
    c=replace(c,'''        on_final();
        // Only the thread that dropped the last reference can destroy the proxy.''',
              '''        on_final();
        if unsafe { (*this).interfaces }.contains(&windows::Win32::Graphics::Direct3D12::ID3D12PipelineState::IID) {
            crate::diagnostics::memory::PIPELINE_PROXY.release(Layout::new::<Proxy<N, S>>().size() as u64);
        }
        // Only the thread that dropped the last reference can destroy the proxy.''')
    g=replace(old[G],"    pub(crate) static RENDER_HEAP_OWNER: Counter = Counter::new();",
              "    pub(crate) static RENDER_HEAP_OWNER: Counter = Counter::new();\n    pub(crate) static PIPELINE_PROXY: Counter = Counter::new();")
    g=replace(g,'''                std::process::id()));
        }
    }

    #[cfg(test)]
    mod tests {''',
              '''                std::process::id()));
        }
        let (acquired, released, count) = PIPELINE_PROXY.snapshot();
        super::log(&format!(
            "WORMHOLE_PSO pid={} sample={id} unix_ms={ms} acquired_bytes={acquired} released_bytes={released} acquisitions={count}",
            std::process::id()));
        let (idle, flight, created, reused) = crate::device::placement::spares::snapshot();
        super::log(&format!(
            "WORMHOLE_READBACK pid={} sample={id} unix_ms={ms} idle_bytes={idle} outstanding_bytes={flight} created={created} reused={reused}",
            std::process::id()));
    }

    #[cfg(test)]
    mod tests {''')
    spares=Path(__file__).with_name("readback_spares.rs").read_text()
    return old,{P:p,W:w,Q:q,U:u,C:c,G:g,S:spares}

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine",type=Path)
    parser.add_argument("output",type=Path)
    a=parser.parse_args()
    engine,out=a.engine.resolve(),a.output.resolve()
    if out.exists() or out==engine or engine in out.parents:
        parser.error("output must be fresh and outside the input engine")
    old,new=prepare(engine)
    out.mkdir(mode=0o700,parents=True)
    receipt={}
    for path in new:
        receipt[path]={}
        for folder,value in (("before",old[path]),("after",new[path])):
            receipt[path][folder]=None if value is None else hashlib.sha256(value.encode()).hexdigest()
            if value is not None:
                dest=out/folder/path
                dest.parent.mkdir(parents=True,exist_ok=True)
                dest.write_bytes(value.encode())
    (out/"manifest.json").write_text(json.dumps(receipt,indent=2)+"\n")
    print("Prepared bounded readback and memory ownership candidate.")

if __name__=="__main__":
    main()
