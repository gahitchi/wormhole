#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Run the public guest ABI fixture against the actual native Linux server."""
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import time

def words(*v):
    return struct.pack("<" + "I" * len(v), *v)

def main():
    host, guest, work = map(lambda x: Path(x).resolve(), sys.argv[1:4])
    texture = sys.argv[4:] == ['texture']
    if sys.argv[4:] and not texture: raise ValueError('unknown fixture mode')
    work.mkdir(parents=True, exist_ok=False)
    rts = words(1,1,24,1,104,0,0,0,36,3,44,0,1,3,1,2,1,1,5,1,0,2,1,7,1,1,
                0,3,3,3,0,1,8,2,0,0,0,1,0)
    root = b"DXBC" + bytes(16) + words(1,44+len(rts),1,36) + b"RTS0" + words(len(rts)) + rts
    shader = b"public synthetic guest e2e"
    glsl = b"""#version 450
layout(local_size_x=1) in;
layout(set=1,binding=3) uniform texture2D src;
layout(set=1,binding=1029,rgba32f) uniform writeonly image2D dst;
layout(set=1,binding=2055,std140) uniform Params { vec4 mul; vec4 add; } params;
layout(set=1,binding=3072) uniform sampler sample_state;
void main(){ivec2 x=ivec2(gl_GlobalInvocationID.xy);vec2 uv=(vec2(x)+vec2(0.5))/vec2(8,2);imageStore(dst,x,textureLod(sampler2D(src,sample_state),uv,0.0)*params.mul+params.add);}
"""
    if texture:
        glsl = glsl.replace(b"texture2D",b"texture1D").replace(b"image2D",b"image1D").replace(b"sampler2D",b"sampler1D")
        glsl = glsl.replace(b"ivec2 x=ivec2(gl_GlobalInvocationID.xy);vec2 uv=(vec2(x)+vec2(0.5))/vec2(8,2);",b"int x=int(gl_GlobalInvocationID.x);float uv=(float(x)+0.5)/8.0;")
        shader = b"public synthetic guest texture e2e"
    spv = subprocess.run(["glslc","-fshader-stage=compute","-o","-","-"],input=glsl,stdout=subprocess.PIPE,check=True).stdout
    pkg = b"WHCSO1\0\0" + words(1,len(root),len(shader),len(spv),4) + root + shader + spv + words(1,3,0,1,1029,1,1,2055,2,1,3072,3)
    digest = lambda b: hashlib.sha256(b).hexdigest()
    physical = [dict(set=1,register=r,kind=k,normalized_binding=r+1024*k,byte_offset=o) for r,k,o in [(3,0,64),(5,1,0),(7,2,96)]]
    bindings = [
        dict(set=1,binding=3,kind="sampled_image",count=1,dimension="2D",arrayed=0,multisampled=0,format="Unknown"),
        dict(set=1,binding=1029,kind="storage_image",count=1,dimension="2D",arrayed=0,multisampled=0,format="Rgba32f"),
        dict(set=1,binding=2055,kind="uniform_buffer",count=1),
        dict(set=1,binding=3072,kind="sampler",count=1)]
    if texture:
        for binding in bindings:
            if "dimension" in binding: binding["dimension"] = "1D"
    (work/"public.pkg").write_bytes(pkg)
    (work/"public.json").write_text(json.dumps([dict(index=0,root_sha256=digest(root),shader_sha256=digest(shader),
        normalized_spirv_sha256=digest(spv),physical_resources=physical,bindings=bindings)]))
    (work/"request.bin").write_bytes(words(len(root),len(shader))+root+shader)
    env = dict(os.environ,WORMHOLE_NATIVE_RETAIL_COMPUTE=str(work/"public.pkg"),
               WORMHOLE_NATIVE_RETAIL_BINDINGS=str(work/"public.json"), WORMHOLE_REQUIRE_CPU="1")
    env.pop("WORMHOLE_NATIVE_ARENA",None)
    ready = work/"ready"
    with (work/"host.log").open("wb") as log:
        proc = subprocess.Popen([str(host),str(ready),str(work)],env=env,stdout=log,stderr=subprocess.STDOUT)
        try:
            deadline = time.monotonic()+15
            while not ready.exists() or not ready.read_text().endswith("\n"):
                if proc.poll() is not None or time.monotonic()>deadline:
                    raise RuntimeError("native host failed readiness")
                time.sleep(.05)
            port,token = ready.read_text().split()
            env.update(WORMHOLE_NATIVE_PORT=port,WORMHOLE_NATIVE_TOKEN=token)
            with (work/"guest.log").open("wb") as guest_log:
                subprocess.run(["wine",str(guest)],cwd=work,env=env,stdout=guest_log,stderr=subprocess.STDOUT,check=True,timeout=90)
            if proc.wait(timeout=15)!=0:
                raise RuntimeError("native host failed")
            guest_text=(work/"guest.log").read_text(errors="replace")
            host_text=(work/"host.log").read_text(errors="replace")
            assert "Vulkan validation ERROR" not in host_text
            if texture:
                assert "V07 TYPED_TEXTURE_E2E PASS bytes=256 dispatches=2 partial_write=1 padding=1 rejected=2" in guest_text
                assert host_text.count("V07 IMAGE_TABLE_DISPATCH_COMPLETED count=1") == 2
                assert guest_text.count("V07 TYPED_ADDRESS_TEXTURE_SYNC uploads=2 writebacks=1 dispatches=1") == 2
                assert guest_text.count("V07 TYPED_ADDRESS_CBV_SYNC count=1 dispatches=1") == 2
                print("V07 GUEST_ADDRESS_TEXTURE_VULKAN PASS bytes=256 padding=1 partial_write=1")
            else:
                assert "V07 TYPED_GUEST_E2E PASS bytes=256 deferred=1 native_dispatch=1" in guest_text
                assert "V07 TYPED_ADDRESS_CBV_E2E PASS bytes=512 dispatches=2 overlap_rejected=1 guard_page=1" in guest_text
                assert host_text.count("V07 IMAGE_TABLE_DISPATCH_COMPLETED count=1") == 3
                assert guest_text.count("V07 TYPED_ADDRESS_CBV_SYNC count=1 dispatches=1") == 2
                print("V07 GUEST_HOST_VULKAN_E2E PASS bytes=256 software_only=1")
                print("V07 GUEST_ADDRESS_CBV_VULKAN PASS bytes=512 fresh_per_submit=1")
        finally:
            if proc.poll() is None:
                proc.terminate()
                try: proc.wait(timeout=5)
                except subprocess.TimeoutExpired: proc.kill();proc.wait()
            # Authentication material is never retained with the CI receipts.
            ready.unlink(missing_ok=True)
            for name in ("host.log","guest.log"):
                path=work/name
                if path.exists(): print(path.read_text(errors="replace"))

if __name__=="__main__":
    main()
