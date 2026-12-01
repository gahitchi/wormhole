#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Execute trusted V03A synthetic compiler fixtures, never title modules."""
import argparse
import hashlib
import json
import pathlib
import subprocess
def sha(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()
def main():
    p=argparse.ArgumentParser()
    p.add_argument("--binary",type=pathlib.Path,required=True)
    p.add_argument("--compiler",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    mode=p.add_mutually_exclusive_group()
    mode.add_argument("--software",action="store_true")
    mode.add_argument("--tail-only",action="store_true")
    a=p.parse_args()
    a.out.mkdir(parents=True,exist_ok=False)
    r=json.loads((a.compiler/"receipt.json").read_text())
    assert r["scope"]=="synthetic_listing_translation_only"
    assert r.get("software_integer",False) is a.software
    assert r["upstream_commit"]=="05b8a67a96c16eb026177cc0d9278a9fba4d7a39"
    assert r["upstream_tree"]=="0f038ae6c6fdb4fd2ef765367a7bd4593e05b997"
    binary_input=r.get("input_kind","listing")=="rdna2_binary"
    rows={(x["mode"],x["shader"]):x for x in r["records"]}
    assert len(rows)==len(r["records"])==4
    cases=[("tail",64)] if a.software else [(mode,wave) for mode in (("tail",) if a.tail_only else ("full","tail")) for wave in (32,64)]
    results=[]
    for mode,wave in cases:
        name=f"cs_wave{wave}"
        row=rows[mode,name];meta=row["metadata"];module=a.compiler/mode/(name+".spv")
        assert sha(module)==row["sha256"]
        if binary_input:
            assert sha(a.compiler/"inputs"/(name+".bin"))==row["code_sha256"]
            assert sha(a.compiler/"inputs/disasm"/(name+".s"))==meta["src_sha256"]
        assert meta["stage"]=="cs" and meta["wave64"] is (wave==64)
        assert meta["local_size"]==[wave,1,1] and meta["user_sgprs"]==2 and meta["bindings"]==[]
        assert set(meta["features"])<= {"bufferDeviceAddress","shaderInt64"}
        assert meta["push_constant_bytes"]==(128 if mode=="tail" else 144)
        assert set(meta.get("float_controls",[]))==(set() if a.software else
            {"shaderSignedZeroInfNanPreserveFloat32","shaderDenormPreserveFloat16"})
        if a.software:
            assert not binary_input, "software fixture uses original reviewed listing"
            # This profile is reserved for the exact independent integer listing.
            assert (a.compiler/"inputs/disasm/cs_wave64.s").read_text()==(
                "; cs_wave64\n\tv_lshlrev_b32 v1, 2, v0\n"
                "\tv_readlane_b32 s2, v0, 40\n\tv_mov_b32 v2, s2\n"
                "\tglobal_store_dword v1, v2, s[0:1]\n\ts_endpgm\n")
        if mode=="tail":assert meta["pc_tail"]=={"set":1,"binding":0,"bytes":16}
        if wave==64:assert meta["wave64_exchange"]=="workgroup" and meta["subgroup_size"] is None
        else:assert meta["subgroup_size"]==32
        assert row["expected_words"]==(list(range(32)) if wave==32 else [40]*64)
        subprocess.run(["spirv-val","--target-env","vulkan1.3",str(module)],check=True)
        cmd=[str(a.binary.resolve()),"--translated-wave",str(module.resolve()),str(wave),mode]
        run=subprocess.run(cmd,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=90)
        (a.out/f"{mode}-{wave}.log").write_text(run.stdout)
        print(run.stdout,end="")
        assert run.returncode==0
        assert f"V03 TRANSLATED PASS wave={wave} abi={mode} guest_va=256 checked_bytes=1024 validation_errors=0" in run.stdout
        results.append({"wave":wave,"mode":mode,"module_sha256":row["sha256"],"checked_bytes":1024})
    (a.out/"receipt.json").write_text(json.dumps({"scope":"synthetic_translated_compute","input_kind":r.get("input_kind","listing"),"software_only":a.software,"software_integer":a.software,"binary_sha256":sha(a.binary),"results":results},indent=2)+"\n")
    print(f"V03 TRANSLATED GPU PASS modules={len(results)} software_only={str(a.software).lower()}")
if __name__=="__main__":
    main()
