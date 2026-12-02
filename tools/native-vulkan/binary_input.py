#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Actual binary input, no dependence on manually transcribed disassembly."""
import pathlib
import re
import subprocess
import sys
MAX_CODE=1024*1024

def assemble_fixture(lines, wave, output):
    cmd=["llvm-mc","-triple=amdgcn-amd-amdhsa","-mcpu=gfx1030",
         "-mattr=+wavefrontsize"+str(wave),"-show-encoding"]
    p=subprocess.run(cmd,input="\n".join(lines)+"\n",text=True,
                     stdout=subprocess.PIPE,stderr=subprocess.PIPE,check=True,timeout=60)
    enc=re.findall(r"encoding:\s*\[([^]]+)\]",p.stdout)
    if len(enc)!=len(lines):
        raise RuntimeError("LLVM output did not encode every instruction")
    data=bytes(int(x.strip(),16) for item in enc for x in item.split(","))
    output.write_bytes(data)
    output.with_suffix(".llvm.txt").write_text(p.stdout+p.stderr)

def decode_binary(upstream, code, wave, listing, *, timeout=60):
    if wave not in (32,64) or not 0<code.stat().st_size<=MAX_CODE or code.stat().st_size%4:
        raise ValueError("invalid bounded RDNA2 code")
    # Import the exact pinned external decoder from its exported tools.
    snippet="""import pathlib,sys
sys.path.insert(0,sys.argv[1])
import rdna2_decode
raw=pathlib.Path(sys.argv[2]).read_bytes()
text,invalid=rdna2_decode.disasm_bytes(raw,mcpu="gfx1030",wave32=sys.argv[3]=="32")
if invalid or not text.strip():
    raise SystemExit("RDNA2 decoder rejected instruction words")
pathlib.Path(sys.argv[4]).write_text(text)
"""
    subprocess.run([sys.executable,"-I","-B","-c",snippet,str(upstream/"tools"),str(code),str(wave),str(listing)],
                   check=True,timeout=timeout)
    # Verify that the decoder's reported instruction encodings cover the
    # exact input byte sequence, including all literal/extension words.
    enc=re.findall(r"encoding:\s*\[([^]]+)\]",listing.read_text())
    actual=bytes(int(x.strip(),16) for item in enc for x in item.split(","))
    if actual!=code.read_bytes():
        raise RuntimeError("decoder did not account for every input byte")
