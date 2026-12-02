#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Independent, software-only shader oracle for inline/table scheduling.

Produces a synthetic FSPX request and exact-input compiler-interface fixture.
It deliberately does NOT translate RDNA2. The real translator qualification
is a separate gate using an authorized pinned upstream checkout.
"""
import argparse
import hashlib
import json
import pathlib
import struct
import subprocess

from binary_input import assemble_fixture
from prepare_compute_library import fspx_container

PREFIX = """#version 450
#extension GL_EXT_buffer_reference : require
#extension GL_EXT_shader_explicit_arithmetic_types_int64 : require
layout(local_size_x=64) in;
layout(buffer_reference, std430, buffer_reference_align=4) buffer Words {
    uint words[];
};
layout(set=1, binding=0, std140) uniform Address { uvec4 data; } root;
layout(push_constant) uniform Args { uint words[32]; } args;
uint64_t base() { return uint64_t(root.data.x) | (uint64_t(root.data.y) << 32); }
"""
INLINE = PREFIX + """
void main() {
    uint i=gl_LocalInvocationID.x;
    Words(base()+uint64_t(args.words[6])).words[i]=args.words[4];
    Words(base()+uint64_t(args.words[8])).words[i]=args.words[5];
}
"""
TABLE = PREFIX + """
void main() {
    uint i=gl_LocalInvocationID.x;
    Words descriptor=Words(base()+uint64_t(args.words[4]));
    uint offset=descriptor.words[0];
    if (descriptor.words[1]==0u && descriptor.words[2]==256u &&
        descriptor.words[3]==0x30000facu)
        Words(base()+uint64_t(offset)).words[i]=args.words[5];
}
"""

def words(*v):
    return struct.pack("<"+"I"*len(v),*v)

def prepare(out, table):
    out.mkdir(parents=True,exist_ok=False)
    if table:
        root=words(1,2,24,0,0,0,0,0,48,1,0,76,1,56,1,1,0,0,0,0,0,1)
        code=["s_mov_b32 s6, s4","s_mov_b32 s7, 0","s_load_dwordx4 s[8:11], s[6:7], 0x0","s_waitcnt lgkmcnt(0)","v_lshlrev_b32 v1, 2, v0","v_mov_b32 v2, s5","buffer_store_dword v2, v1, s[8:11], 0 offen","s_endpgm"]
        sgprs,kinds,glsl=6,"----tc",TABLE
    else:
        root=words(1,3,24,0,0,0,1,0,60,4,0,72,4,0,80,0,0,2,0,0,1,0)
        code=["v_lshlrev_b32 v1, 2, v0","v_mov_b32 v2, s4","global_store_dword v1, v2, s[6:7]","v_mov_b32 v2, s5","global_store_dword v1, v2, s[8:9]","s_endpgm"]
        sgprs,kinds,glsl=10,"----cclhlh",INLINE
    (out/"root.guest").write_bytes(b"DXBC"+bytes(16)+words(1,44+len(root),1,36)+b"RTS0"+words(len(root))+root)
    assemble_fixture(code,64,out/"new.bin")
    raw=(out/"new.bin").read_bytes()
    blob=bytearray(fspx_container(raw,configured=True))
    off=struct.unpack_from("<I",blob,32)[0]
    assert blob[off:off+4]==b"ACCC"
    struct.pack_into("<I",blob,off+8+48+24,sgprs*2)
    (out/"cs.guest").write_bytes(blob)
    src,spv=out/"fixture.comp",out/"fixture.spv"
    src.write_text(glsl)
    subprocess.run(["glslangValidator","-V","--target-env","vulkan1.3","-o",str(spv),str(src)],check=True)
    subprocess.run(["spirv-val","--target-env","vulkan1.3",str(spv)],check=True)
    sha=hashlib.sha256(raw).hexdigest()
    module_sha=hashlib.sha256(spv.read_bytes()).hexdigest()
    # The fixture compiler cannot accept any other program, argument ABI,
    # non-software mode, or altered module. No production code is replaced.
    script=f"""import hashlib,pathlib,sys
d=pathlib.Path(__file__).resolve().parent
expected=['--source',str(d),'--software-integer','--user-sgprs','{sgprs}','--root-kinds={kinds}']
raw=sys.stdin.buffer.read(1048577)
module=(d/'fixture.spv').read_bytes()
if sys.argv[1:]!=expected or hashlib.sha256(raw).hexdigest()!='{sha}' or hashlib.sha256(module).hexdigest()!='{module_sha}':
    raise SystemExit('independent scheduler fixture input mismatch')
sys.stdout.buffer.write(module)
"""
    (out/"fixture-compiler.py").write_text(script)
    (out/"receipt.json").write_text(json.dumps({"scope":"independent_inline_table_scheduler" if table else "independent_inline_scheduler","translated_shader":False,"hardware_verified":False,"raw_sha256":sha,"module_sha256":module_sha},indent=2)+"\n")

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--table",action="store_true")
    a=p.parse_args()
    prepare(a.out.resolve(),a.table)
