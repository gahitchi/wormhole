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

def compile_module(directory, name, source):
    path = directory / name
    path.write_text(source)
    module = path.with_suffix(path.suffix + ".spv")
    subprocess.run(["glslangValidator", "-V", "--target-env", "vulkan1.2",
                    "-o", str(module), str(path)], check=True)
    subprocess.run(["spirv-val", "--target-env", "vulkan1.2", str(module)], check=True)
    return module

def root_file(directory, space, register):
    # DXBC envelope carrying an RTS0 v1.1 root SRV.
    words = [0x43425844, 0, 0, 0, 0, 1, 92, 1, 36,
             0x30535452, 48, 2, 1, 24, 0, 48, 0,
             3, 0, 36, register, space, 0]
    root = directory / "root.dxbc"
    root.write_bytes(struct.pack("<23I", *words))
    return root

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=pathlib.Path, required=True)
    parser.add_argument("--host", type=pathlib.Path, required=True)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)
    host = str(args.host.resolve())
    for space, register in [(3, 0), (1, 7), (0, 19)]:
        directory = args.out / f"s{space}-t{register}"
        directory.mkdir()
        root = root_file(directory, space, register)
        vs = compile_module(directory, "control.vert", VS.replace("set=3,binding=0", f"set={space},binding={register}"))
        ps = compile_module(directory, "control.frag", PS)
        ps2 = compile_module(directory, "alternate.frag", PS2)
        command = [host, "--general-raster-control", str(root), str(vs), str(ps), str(ps2)]
        subprocess.run(command, check=True, timeout=120)
        if space == 3:
            bad = compile_module(directory, "mismatch.frag",
                PS.replace("in vec4 value", "in vec3 value").replace("color = value;", "color = vec4(value,1);"))
            mismatch = subprocess.run([host, "--general-raster-control", str(root), str(vs), str(bad), str(ps2)],
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=120)
            if mismatch.returncode == 0 or "stage linkage type mismatch" not in mismatch.stdout:
                raise RuntimeError(f"stage mismatch not rejected as expected:\n{mismatch.stdout}")
            wrong_root = root_file(directory, space, register + 1)
            mismatch = subprocess.run([host, "--general-raster-control", str(wrong_root), str(vs), str(ps), str(ps2)],
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=120)
            if mismatch.returncode == 0 or "retail vertex root SRV mismatch" not in mismatch.stdout:
                raise RuntimeError(f"root mismatch not rejected as expected:\n{mismatch.stdout}")
            root_file(directory, space, register)
            print("V07 GENERAL_RASTER NEGATIVE PASS stage=1 root=1", flush=True)
    print("V07 GENERAL_RASTER MATRIX PASS coordinates=3 families_per_coordinate=2 draws=21 pixels=1344 negatives=2", flush=True)

if __name__ == "__main__":
    main()
