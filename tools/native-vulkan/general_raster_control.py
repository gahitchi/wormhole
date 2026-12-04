#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Synthetic shader inputs; no game data required."""
import argparse
import pathlib
import struct
import subprocess

VS = """#version 450
layout(set=3,binding=0,std430) readonly buffer Root {
    vec4 positions[3];
    vec4 rgba;
} root;
layout(location=0) out vec4 value;
void main() {
    gl_Position = root.positions[gl_VertexIndex];
    value = root.rgba;
}
"""
PS = """#version 450
layout(location=0) in vec4 value;
layout(location=0) out vec4 color;
void main() { color = value; }
"""
PS2 = PS.replace("color = value;", "color = value.grba;")

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=pathlib.Path, required=True)
    parser.add_argument("--host", type=pathlib.Path, required=True)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)
    # DXBC envelope carrying an RTS0 v1.1 root SRV at t0, space3.
    words = [0x43425844, 0, 0, 0, 0, 1, 92, 1, 36,
             0x30535452, 48, 2, 1, 24, 0, 48, 0,
             3, 0, 36, 0, 3, 0]
    root = args.out / "root.dxbc"
    root.write_bytes(struct.pack("<23I", *words))
    modules = []
    for name, source in [("control.vert", VS), ("control.frag", PS), ("alternate.frag", PS2)]:
        path = args.out / name
        path.write_text(source)
        module = path.with_suffix(path.suffix + ".spv")
        subprocess.run(["glslangValidator", "-V", "--target-env", "vulkan1.2",
                        "-o", str(module), str(path)], check=True)
        subprocess.run(["spirv-val", "--target-env", "vulkan1.2", str(module)], check=True)
        modules.append(module)
    subprocess.run([str(args.host.resolve()), "--general-raster-control",
                    str(root), *(str(p) for p in modules)], check=True, timeout=120)

if __name__ == "__main__":
    main()
