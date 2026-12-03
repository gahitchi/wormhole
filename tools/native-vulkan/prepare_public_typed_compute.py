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
    root = words([0x43425844,0,0,0,0,1,128,1,36,0x30535452,84,
                  1,1,24,0,0,0,0,0,36,2,44,0,1,3,1,2,1,1,5,1,0])
    shader = b"public synthetic float image table"
    source = """#version 450
#extension GL_EXT_samplerless_texture_functions : require
layout(local_size_x=1) in;
layout(set=1,binding=3) uniform texture2D src;
layout(set=1,binding=1029,rgba32f) uniform writeonly image2D dst;
void main(){ivec2 x=ivec2(gl_GlobalInvocationID.xy);imageStore(dst,x,texelFetch(src,x,0)*2.0+1.0);}
"""
    spv = subprocess.run(["glslc","-fshader-stage=compute","-o","-","-"],input=source.encode(),check=True,stdout=subprocess.PIPE).stdout
    (out/"public.spv").write_bytes(spv)
    subprocess.run(["spirv-val","--target-env","vulkan1.3",str(out/"public.spv")],check=True)
    (out/"public.pkg").write_bytes(b"WHCSO1\0\0"+words([1,len(root),len(shader),len(spv),2])+root+shader+spv+words([1,3,0,1,1029,1]))
    digest = lambda b: hashlib.sha256(b).hexdigest()
    meta = [{"index":0,"root_sha256":digest(root),"shader_sha256":digest(shader),"normalized_spirv_sha256":digest(spv),
             "physical_resources":[{"set":1,"register":3,"kind":0,"normalized_binding":3,"byte_offset":64},
                                   {"set":1,"register":5,"kind":1,"normalized_binding":1029,"byte_offset":0}],
             "bindings":[{"set":1,"binding":3,"kind":"sampled_image","count":1,"dimension":"2D","arrayed":0,"multisampled":0,"format":"Unknown"},
                         {"set":1,"binding":1029,"kind":"storage_image","count":1,"dimension":"2D","arrayed":0,"multisampled":0,"format":"Rgba32f"}]}]
    (out/"public.json").write_text(json.dumps(meta))
if __name__ == "__main__":
    main()
