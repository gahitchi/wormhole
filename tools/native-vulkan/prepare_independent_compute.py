#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Independent software-only compute fixture; no guest ISA translation."""
import argparse
import hashlib
import json
import pathlib
import struct
import subprocess

from prepare_pso_library import container

GLSL = """#version 450
#extension GL_EXT_buffer_reference : require
#extension GL_EXT_shader_explicit_arithmetic_types_int64 : require
layout(local_size_x=64) in;
layout(buffer_reference, std430, buffer_reference_align=4) buffer Target {
    uint words[];
};
layout(set=1, binding=0, std140) uniform Address {
    uvec4 data;
} root;
void main() {
    uint64_t address = uint64_t(root.data.x) | (uint64_t(root.data.y) << 32);
    Target(address).words[gl_LocalInvocationID.x] = 40u;
}
"""

def prepare(out):
    out.mkdir(parents=True, exist_ok=False)
    root = b"DXBC" + bytes(16) + struct.pack("<4I",1,88,1,36) + b"RTS0" + struct.pack("<I",44) + struct.pack("<11I",1,1,24,0,44,0,4,0,36,0,0)
    # Opaque synthetic identity, never an actual translated retail program.
    guest = container(b"independent compute root UBO fixture", 5)
    src, spv = out/"fixture.comp", out/"fixture.spv"
    src.write_text(GLSL)
    subprocess.run(["glslangValidator","-V","--target-env","vulkan1.3","-o",str(spv),str(src)],check=True)
    subprocess.run(["spirv-val","--target-env","vulkan1.3",str(spv)],check=True)
    module = spv.read_bytes()
    parts = [root,guest,module]
    package = b"WHCPSO1\0" + struct.pack("<3I",*(len(p) for p in parts)) + b"".join(parts)
    (out/"compute.whcso").write_bytes(package)
    (out/"root.guest").write_bytes(root)
    (out/"cs.guest").write_bytes(guest)
    (out/"receipt.json").write_text(json.dumps({
        "scope":"independent_glsl_software_compute",
        "translated_shader":False,"hardware_verified":False,
        "package_sha256":hashlib.sha256(package).hexdigest(),
        "module_sha256":hashlib.sha256(module).hexdigest(),
    },indent=2)+"\n")
    print("INDEPENDENT COMPUTE PACKAGE PASS")

if __name__ == "__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--out",type=pathlib.Path,required=True)
    prepare(p.parse_args().out)
