#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Run the public guest ABI fixture against the actual native Linux server."""
import argparse
import re
import shutil
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import time

def require(condition, message):
    if not condition:
        raise RuntimeError(message)

def words(*v):
    return struct.pack("<" + "I" * len(v), *v)

def fixture_environment(base,device=None):
    env={k:v for k,v in base.items() if not k.startswith(("WORMHOLE_","WH_PUBLIC_","WH_TEST_"))}
    if device is None:
        env["WORMHOLE_REQUIRE_CPU"]="1"
    else:
        require(re.fullmatch(r"[0-9a-f]{4}:[0-9a-f]{4}",device) is not None,"explicit vendor:device required")
        env["WORMHOLE_REQUIRE_DEVICE_ID"]=device
    env["VK_LAYER_ENABLES"]="VK_VALIDATION_FEATURE_ENABLE_SYNCHRONIZATION_VALIDATION_EXT"
    return env

def selected_device(host_text,device):
    identities=[line for line in host_text.splitlines() if line.startswith("selected_identity ")]
    require(len(identities)==1,"expected exactly one Vulkan device identity")
    identity=identities[0]
    if device is None:
        require("type=CPU " in identity,"expected CPU Vulkan device")
    else:
        vendor,product=device.split(":")
        require(identity.startswith(f"selected_identity vendor={vendor} device={product} ") and
                "type=CPU " not in identity,"unexpected physical device")
    return identity

def main():
    p=argparse.ArgumentParser(description=__doc__)
    for name in ("host","guest","work"):
        p.add_argument(name,type=Path)
    p.add_argument("mode",nargs="?",default="")
    p.add_argument("--device",help="Require exact non-CPU Vulkan vendor:device instead of CPU qualification")
    p.add_argument("--synthetic-xmem",type=Path,help="Public fixture DLL only; never use a real runtime DLL")
    a=p.parse_args()
    host,guest,work=(x.resolve() for x in (a.host,a.guest,a.work))
    mode=a.mode
    device=a.device
    profiles={"mixed-depth-draw":1,"mixed-depth-lequal":2,"mixed-depth-greater":3,"mixed-depth-gequal":4,
        "mixed-depth-less-read":5,"mixed-depth-greater-read":6}
    depth_profile=profiles.get(mode,0)
    if (mode not in ("","texture","raw-line","raw-plane","tiled-plane","tiled-array","mixed","mixed-buffer","mixed-raster","mixed-present","mixed-msaa","mixed-depth") and not depth_profile): raise ValueError("unknown fixture mode")
    texture = bool(mode)
    tiled = mode.startswith("tiled-")
    raw = mode.startswith("raw-")
    work.mkdir(parents=True, exist_ok=False)
    if a.synthetic_xmem is not None:
        require(mode=="mixed-buffer" and device is None,"synthetic XMem fixture is CPU qualification only")
        require(a.synthetic_xmem.is_file() and a.synthetic_xmem.name=="typed-xmem-fixture.dll","invalid synthetic XMem input")
        shutil.copyfile(a.synthetic_xmem,work/"xmem.dll")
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
        if mode=="raw-line":
            glsl=glsl.replace(b"texture1D src",b"texture1DArray src").replace(b"sampler1D(src,sample_state),uv",b"sampler1DArray(src,sample_state),vec2(uv,0.0)")
        elif mode=="raw-plane":
            glsl=glsl.replace(b"texture1D src",b"texture2DArray src").replace(b"sampler1D(src,sample_state),uv",b"sampler2DArray(src,sample_state),vec3(uv,0.25,0.0)")
        elif mode=="tiled-plane":
            glsl=glsl.replace(b"texture1D src",b"texture2D src").replace(b"sampler1D(src,sample_state),uv",b"sampler2D(src,sample_state),vec2(0.5)")
        elif mode=="tiled-array":
            glsl=glsl.replace(b"texture1D src",b"texture2DArray src").replace(b"sampler1D(src,sample_state),uv",b"sampler2DArray(src,sample_state),vec3(0.5,0.5,float(x&1))")
        if raw or tiled: shader+=mode.encode()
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
        if raw:
            bindings[0]["arrayed"]=1
            if mode=="raw-plane": bindings[0]["dimension"]="2D"
        if tiled:
            bindings[0]["dimension"]="2D"
            bindings[0]["arrayed"]=int(mode=="tiled-array")
    (work/"public.pkg").write_bytes(pkg)
    (work/"public.json").write_text(json.dumps([dict(index=0,root_sha256=digest(root),shader_sha256=digest(shader),
        normalized_spirv_sha256=digest(spv),physical_resources=physical,bindings=bindings)]))
    (work/"request.bin").write_bytes(words(len(root),len(shader))+root+shader)
    env = fixture_environment(os.environ,device)
    env.update(WORMHOLE_NATIVE_RETAIL_COMPUTE=str(work/"public.pkg"),
               WORMHOLE_NATIVE_RETAIL_BINDINGS=str(work/"public.json"))
    env["WH_PUBLIC_TEXTURE_MODE"]=mode
    if a.synthetic_xmem is not None:
        env["WH_PUBLIC_XMEM"]="1"
        env["WINEDLLOVERRIDES"]="xmem=n;mscoree=d;mshtml=d"
    if mode in ("mixed-raster","mixed-present") or depth_profile:
        # Public synthetic raster pair using the exact supported root ABI.
        # Neither the title's root hash nor its bytecode is embedded.
        rts_raster=words(2,1,24,0,48,0,3,0,36,0,3,0)
        raster_root=b"DXBC"+bytes(16)+words(1,44+len(rts_raster),1,36)+b"RTS0"+words(len(rts_raster))+rts_raster
        vs_code=b"public synthetic vertex";ps_code=b"public synthetic fragment"
        vs=b"""#version 450
layout(set=3,binding=0,std430) readonly buffer Source { vec4 data[]; } src;
layout(location=0) flat out vec4 color;
void main(){
    vec2 p[3]=vec2[](vec2(-1,-1),vec2(3,-1),vec2(-1,3));
    gl_Position=vec4(p[gl_VertexIndex],0,1);
    float v=src.data[0].x;
    color=vec4(v==2.0?1.0:0.0,v==3.0?1.0:0.0,0.0,1.0);
}
"""
        ps=b"""#version 450
layout(location=0) flat in vec4 color;
layout(location=0) out vec4 out_color;
void main(){out_color=color;}
"""
        if depth_profile:
            env["WORMHOLE_NATIVE_RETAIL_DEPTH_TEST"]="1"
            vs=vs.replace(b"gl_Position=vec4(p[gl_VertexIndex],0,1);",b"gl_Position=vec4(p[gl_VertexIndex%3],0,1);")
            depths={1:(0.25,0.75,0.375),2:(0.5,0.75,0.5),3:(0.75,0.25,0.625),
                4:(0.5,0.25,0.5),5:(0.25,0.75,0.375),6:(0.75,0.25,0.625)}
            first,other,second=depths[depth_profile]
            vs=vs.replace(b"color=vec4(v==2.0?1.0:0.0,v==3.0?1.0:0.0,0.0,1.0);",
                f"gl_Position.z=gl_VertexIndex>=3?{second}:(v==2.0?{first}:{other});color=gl_VertexIndex>=3?vec4(1,1,0,1):vec4(v==2.0?1.0:0.0,v==3.0?1.0:0.0,0,1);".encode())
        def compile_stage(stage,source):
            return subprocess.run(["glslc","--target-env=vulkan1.2","-fshader-stage="+stage,"-o","-","-"],input=source,stdout=subprocess.PIPE,check=True).stdout
        parts=[raster_root,vs_code,ps_code,compile_stage("vertex",vs),compile_stage("fragment",ps)]
        (work/"public-raster.whpso").write_bytes(b"WHPSO1\0\0"+words(*(len(p) for p in parts))+b"".join(parts))
        (work/"raster-request.bin").write_bytes(words(28,(depth_profile<<16)|20 if depth_profile else 0,*(len(p) for p in parts[:3]))+b"".join(parts[:3]))
        env["WORMHOLE_NATIVE_RETAIL_PSO"]=str(work/"public-raster.whpso")
    if mode=="mixed-present":
        env["WORMHOLE_NATIVE_PRESENT"]="1"
        env["WORMHOLE_NATIVE_DYNAMIC_PRESENT"]="1"
    ready = work/"ready"
    with (work/"host.log").open("wb") as log:
        proc = subprocess.Popen([str(host),str(ready),str(work)],env=env,stdout=log,stderr=subprocess.STDOUT)
        try:
            deadline = time.monotonic()+15
            while not ready.exists() or not ready.read_text().endswith("\n"):
                if proc.poll() is not None or time.monotonic()>deadline:
                    raise RuntimeError("native host failed readiness")
                time.sleep(.05)
            require(ready.stat().st_mode & 0o077 == 0, "unsafe readiness permissions")
            port,token = ready.read_text().split()
            env.update(WORMHOLE_NATIVE_PORT=port,WORMHOLE_NATIVE_TOKEN=token)
            with (work/"guest.log").open("wb") as guest_log:
                subprocess.run(["wine",str(guest)],cwd=work,env=env,stdout=guest_log,stderr=subprocess.STDOUT,check=True,timeout=90)
            if proc.wait(timeout=15)!=0:
                raise RuntimeError("native host failed")
            guest_text=(work/"guest.log").read_text(errors="replace")
            host_text=(work/"host.log").read_text(errors="replace")
            require("Vulkan validation ERROR" not in host_text, "native Vulkan validation error")
            require("V06E HOST PASS" in host_text, "native host completion missing")
            identity=selected_device(host_text,device)
            layers=[line for line in host_text.splitlines() if line.startswith("validation_layer spec=")]
            require(len(layers)==1, "expected exactly one validation layer identity")
            receipts=[]
            if texture:
                require("V07 TYPED_TEXTURE_E2E PASS bytes=256 dispatches=2 partial_write=1 padding=1 rejected=2" in guest_text, "qualification check 2 failed")
                require(host_text.count("V07 IMAGE_TABLE_DISPATCH_COMPLETED count=1") == 2, "qualification check 3 failed")
                require(guest_text.count("V07 TYPED_ADDRESS_TEXTURE_SYNC uploads=2 writebacks=1 dispatches=1") == 2, "qualification check 4 failed")
                require(guest_text.count("V07 TYPED_ADDRESS_CBV_SYNC count=1 dispatches=1") == 2, "qualification check 5 failed")
                receipts.append("V07 GUEST_ADDRESS_TEXTURE_VULKAN PASS bytes=256 padding=1 partial_write=1")
                if raw:
                    dim="2D" if mode=="raw-plane" else "1D"
                    marker=f"V07 RAW_LINEAR_SRV_E2E PASS dimension={dim} bytes=256 copied=1 malformed_rejected=1 unowned_rejected=1"
                    require(marker in guest_text, "qualification check 6 failed")
                    receipts.append(f"V07 RAW_LINEAR_SRV_VULKAN PASS dimension={dim} bytes=256")
                if tiled:
                    shape="array" if mode=="tiled-array" else "plane"
                    layer_range="1:2" if shape=="array" else "0:1"
                    marker=f"V07 RAW_TILED_SRV_E2E PASS shape={shape} bytes=256 alias_rejected=1 layer_range={layer_range}"
                    require(marker in guest_text, "qualification check 7 failed")
                    require(host_text.count("V07 RETAIL_XG_UPLOAD bytes=")==2, "qualification check 8 failed")
                    receipts.append(f"V07 RAW_TILED_SRV_VULKAN PASS shape={shape} bytes=256 layer_range={layer_range}")
                if mode=="mixed":
                    require("V07 MIXED_EXTERNAL_E2E PASS bytes=256 submissions=2 transitions=4 image_copies=2 buffer_copies=1 barrier=1" in guest_text, "qualification check 9 failed")
                    require(guest_text.count("V07 TYPED_MIXED_EXTERNAL dispatches=1 copies=1 images=6 barriers=1")==2, "qualification check 10 failed")
                    receipts.append("V07 MIXED_EXTERNAL_VULKAN PASS bytes=256 submissions=2")
                if mode=="mixed-buffer":
                    require("V07 MIXED_BUFFER_E2E PASS bytes=256 submissions=2 buffer_copies=3 rejected=4 guard_page=1" in guest_text, "qualification check 11 failed")
                    require(guest_text.count("V07 TYPED_MIXED_EXTERNAL dispatches=1 copies=3 images=6 barriers=1")==2, "qualification check 12 failed")
                    require(guest_text.count("V07 TYPED_MIXED_BUFFER_SYNC uploads=2 writebacks=2")==2, "qualification check 13 failed")
                    receipts.append("V07 MIXED_BUFFER_VULKAN PASS bytes=256 submissions=2 ordered_writeback=1")
                if mode in ("mixed-raster","mixed-present"):
                    require("V07 MIXED_RASTER_E2E PASS bytes=64 draws=2 submissions=2 invalid_range_rejected=1" in guest_text, "qualification check 14 failed")
                    require(guest_text.count("V07 TYPED_MIXED_EXTERNAL dispatches=1 copies=3 images=10 barriers=1")==2, "qualification check 15 failed")
                    require(guest_text.count("V07 TYPED_MIXED_RASTER draws=1")==2, "qualification check 16 failed")
                    require(host_text.count("V07 RETAIL_DRAW_COMPLETED count=1")==2, "qualification check 17 failed")
                    receipts.append("V07 MIXED_RASTER_VULKAN PASS bytes=64 draws=2 submissions=2")
                if depth_profile:
                    if depth_profile==1:
                        require("V07 MIXED_DEPTH_DRAW_E2E PASS bytes=64 draws=4 submissions=2 depth_write=1 less_rejection=1" in guest_text, "qualification check 18 failed")
                    else:
                        require(f"V07 MIXED_DEPTH_PROFILE_E2E PASS profile={depth_profile} bytes=64 draws=4 submissions=2" in guest_text, "qualification check 19 failed")
                    require(guest_text.count("V07 TYPED_MIXED_EXTERNAL dispatches=1 copies=3 images=13 barriers=1")==2, "qualification check 20 failed")
                    require(guest_text.count("V07 TYPED_MIXED_RASTER draws=2")==2, "qualification check 21 failed")
                    require(host_text.count("V07 RETAIL_DRAW_COMPLETED count=1")==4, "qualification check 22 failed")
                    if depth_profile==1: receipts.append("V07 MIXED_DEPTH_DRAW_VULKAN PASS bytes=64 draws=4 depth_write=1 less_rejection=1")
                    else: receipts.append(f"V07 MIXED_DEPTH_PROFILE_VULKAN PASS profile={depth_profile} bytes=64 draws=4")
                if mode=="mixed-depth":
                    require("V07 MIXED_DEPTH_E2E PASS clears=2 rejected=4 aspects=depth,stencil" in guest_text, "qualification check 23 failed")
                    require(guest_text.count("V07 TYPED_MIXED_EXTERNAL dispatches=1 copies=1 images=9 barriers=1")==2, "qualification check 24 failed")
                    require(guest_text.count("V07 TYPED_MIXED_DEPTH clears=1")==2, "qualification check 25 failed")
                    require(host_text.count("V07 DEPTH_CLEAR_COMPLETED count=1")==2, "qualification check 26 failed")
                    receipts.append("V07 MIXED_DEPTH_VULKAN PASS clears=2 aspects=depth,stencil")
                if mode=="mixed-msaa":
                    require("V07 MIXED_MSAA_E2E PASS samples=4 bytes=64 resolves=2 rejected=3" in guest_text, "qualification check 27 failed")
                    require(guest_text.count("V07 TYPED_MIXED_EXTERNAL dispatches=1 copies=1 images=13 barriers=1")==2, "qualification check 28 failed")
                    require(guest_text.count("V07 TYPED_MIXED_ATTACHMENTS clears=1 resolves=1")==2, "qualification check 29 failed")
                    require(host_text.count("V07 MSAA_RESOLVE_COMPLETED count=1")==2, "qualification check 30 failed")
                    receipts.append("V07 MIXED_MSAA_VULKAN PASS samples=4 bytes=64 resolves=2")
                if mode=="mixed-present":
                    require("V07 MIXED_PRESENT_E2E PASS native=2 external=2 bytes=128 rejected=2" in guest_text, "qualification check 31 failed")
                    require(guest_text.count("V07 TYPED_PRESENT_COMPLETED token=")==4, "qualification check 32 failed")
                    require(host_text.count("V07 RETAIL_DRAW_PRESENTED image=")==2, "qualification check 33 failed")
                    for frame,token in enumerate(range(100,104),1):
                        require(f"V06S PRESENT PASS frame={frame} token={token}" in host_text, "qualification check 34 failed")
                    receipts.append("V07 MIXED_PRESENT_VULKAN PASS native=2 external=2 bytes=128")
            else:
                require("V07 TYPED_GUEST_E2E PASS bytes=256 deferred=1 native_dispatch=1" in guest_text, "qualification check 35 failed")
                require("V07 TYPED_ADDRESS_CBV_E2E PASS bytes=512 dispatches=2 overlap_rejected=1 guard_page=1" in guest_text, "qualification check 36 failed")
                require(host_text.count("V07 IMAGE_TABLE_DISPATCH_COMPLETED count=1") == 3, "qualification check 37 failed")
                require(guest_text.count("V07 TYPED_ADDRESS_CBV_SYNC count=1 dispatches=1") == 2, "qualification check 38 failed")
                receipts.append(f"V07 GUEST_HOST_VULKAN_E2E PASS bytes=256 software_only={int(device is None)}")
                receipts.append("V07 GUEST_ADDRESS_CBV_VULKAN PASS bytes=512 fresh_per_submit=1")
            if a.synthetic_xmem is not None:
                require("V07 TYPED_XMEM_E2E PASS nonidentity=1 remap=1 aliases_rejected=1 leases_balanced=1 writes=8" in guest_text,
                        "missing nonidentity XMem qualification")
                receipts.append("V07 SYNTHETIC_XMEM_VULKAN PASS remap=1 writes=8 leases_balanced=1")
            for receipt in receipts: print(receipt)
            print(f"V07 FIXTURE_DEVICE_PASS mode={mode or 'compute'} selector={device or 'cpu'}")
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
