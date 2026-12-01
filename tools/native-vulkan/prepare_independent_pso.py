#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Independent GLSL fixtures for the software graphics lifecycle gate.

Not translated guest shaders, not a production library, not hardware
qualification. All synthetic identities and shader modules originate here.
"""
import argparse
import hashlib
import json
import pathlib
import struct
import subprocess

VERTEX = """#version 450
void main() {
    const vec2 p[3] = vec2[3](vec2(-1,-1), vec2(3,-1), vec2(-1,3));
    gl_Position = vec4(p[gl_VertexIndex], 0, 1);
}
"""
FRAGMENT = """#version 450
layout(push_constant) uniform Root { vec4 rgba; } root;
layout(location=0) out vec4 color;
void main() { color = root.rgba; }
"""

def wrap(payload, stage):
    # Synthetic WHRD part, never a retail container or compiler receipt.
    part = b"WHRD" + struct.pack("<II", len(payload)+4, stage) + payload
    return b"DXBC"+bytes(16)+struct.pack("<4I",1,36+len(part),1,36)+part

def prepare(out):
    out.mkdir(parents=True,exist_ok=False)
    (out/"pso-library").mkdir()
    root = b"DXBC"+bytes(16)+struct.pack("<4I",1,92,1,36)+b"RTS0"+struct.pack("<I",48)+struct.pack("<12I",1,1,24,0,48,0,1,5,36,0,0,4)
    parts = [root]
    modules = []
    for stage, source, tag in (("vert",VERTEX,1),("frag",FRAGMENT,0)):
        src = out/("fixture."+stage)
        module = out/("fixture."+stage+".spv")
        src.write_text(source)
        subprocess.run(["glslangValidator","-V","--target-env","vulkan1.3","-o",str(module),str(src)],check=True)
        subprocess.run(["spirv-val","--target-env","vulkan1.3",str(module)],check=True)
        parts.append(wrap(source.encode("ascii"),tag))
        modules.append(module.read_bytes())
    all_parts = parts+modules
    package = b"WHPSO1\0\0"+struct.pack("<5I",*(len(p) for p in all_parts))+b"".join(all_parts)
    (out/"pso-library"/"fixture.whpso").write_bytes(package)
    for name,data in zip(("root.guest","vs.guest","ps.guest"),parts):
        (out/name).write_bytes(data)
    (out/"receipt.json").write_text(json.dumps({
        "scope":"independent_glsl_software_graphics_lifecycle",
        "translated_shader":False,"hardware_verified":False,
        "package_sha256":hashlib.sha256(package).hexdigest(),
        "module_sha256":[hashlib.sha256(m).hexdigest() for m in modules],
    },indent=2)+"\n")
    print("INDEPENDENT GLSL PSO PACKAGE PASS")

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--out",type=pathlib.Path,required=True)
    prepare(p.parse_args().out)
