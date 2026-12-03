#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Public synthetic typed compute package, no retail game/compiler inputs."""
import hashlib
import json
import pathlib
import struct
import subprocess
import sys

def main():
    out = pathlib.Path(sys.argv[1])
    out.mkdir(exist_ok=False)
    words = lambda values: struct.pack("<" + "I" * len(values), *values)
    sampler = "--sampler" in sys.argv[2:]
    uniform = "--uniform" in sys.argv[2:]
    payload = [1,1,24,0,0,0,0,0,36,2,44,0,1,3,1,2,1,1,5,1,0]
    if uniform:
        payload[9] = 3
        payload += [2,1,7,0,1]
    if sampler:
        payload[3:5] = [1,4*len(payload)]
        payload += [0x15,3,3,3,0,1,8,0,0,0x3f800000,7,1,0]
    root = words([0x43425844,0,0,0,0,1,44+4*len(payload),1,36,0x30535452,4*len(payload)]+payload)
    shader = b"public synthetic float image table"
    source = """#version 450
#extension GL_EXT_samplerless_texture_functions : require
layout(local_size_x=1) in;
layout(set=1,binding=3) uniform texture2D src;
layout(set=1,binding=1029,rgba32f) uniform writeonly image2D dst;
void main(){ivec2 x=ivec2(gl_GlobalInvocationID.xy);imageStore(dst,x,texelFetch(src,x,0)*2.0+1.0);}
"""
    if sampler:
        source = source.replace("layout(set=1,binding=1029", "layout(set=1,binding=3079) uniform sampler sample_filter;\nlayout(set=1,binding=1029")
        source = source.replace("texelFetch(src,x,0)", "textureLod(sampler2D(src,sample_filter),(vec2(x)+vec2(1.0,0.5))/vec2(8,2),0.0)")
    if uniform:
        source = source.replace("void main()", "layout(set=0,binding=2055,std140) uniform Constants {vec4 value;} params;\nvoid main()")
        source = source.replace("*2.0+1.0", "*2.0+1.0+params.value")
    spv = subprocess.run(["glslc","-fshader-stage=compute","-o","-","-"],input=source.encode(),check=True,stdout=subprocess.PIPE).stdout
    (out/"public.spv").write_bytes(spv)
    subprocess.run(["spirv-val","--target-env","vulkan1.3",str(out/"public.spv")],check=True)
    bindings = [1,3,0,1,1029,1] + ([1,3079,3] if sampler else []) + ([0,2055,2] if uniform else [])
    (out/"public.pkg").write_bytes(b"WHCSO1\0\0"+words([1,len(root),len(shader),len(spv),len(bindings)//3])+root+shader+spv+words(bindings))
    digest = lambda b: hashlib.sha256(b).hexdigest()
    meta = [{"index":0,"root_sha256":digest(root),"shader_sha256":digest(shader),"normalized_spirv_sha256":digest(spv),
             "physical_resources":[{"set":1,"register":3,"kind":0,"normalized_binding":3,"byte_offset":64},
                                   {"set":1,"register":5,"kind":1,"normalized_binding":1029,"byte_offset":0}],
             "bindings":[{"set":1,"binding":3,"kind":"sampled_image","count":1,"dimension":"2D","arrayed":0,"multisampled":0,"format":"Unknown"},
                         {"set":1,"binding":1029,"kind":"storage_image","count":1,"dimension":"2D","arrayed":0,"multisampled":0,"format":"Rgba32f"}]}]
    if sampler:
        meta[0]["bindings"].append({"set":1,"binding":3079,"kind":"sampler","count":1})
    if uniform:
        meta[0]["physical_resources"].append({"set":0,"register":7,"kind":2,"normalized_binding":2055,"byte_offset":32})
        meta[0]["bindings"].append({"set":0,"binding":2055,"kind":"uniform_buffer","count":1})
    (out/"public.json").write_text(json.dumps(meta))
if __name__ == "__main__":
    main()
