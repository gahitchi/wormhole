#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Explicit native-Vulkan synthetic launcher. Never touches a title install."""
import argparse,hashlib,json,os,pathlib,subprocess,sys
def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--backend",choices=["native-vulkan"],required=True)
    p.add_argument("--bundle",type=pathlib.Path,required=True)
    p.add_argument("--revision",required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--wine",default="wine")
    g=p.add_mutually_exclusive_group(required=True);g.add_argument("--software",action="store_true");g.add_argument("--device")
    a=p.parse_args();b=a.bundle.resolve();out=a.out.resolve()
    if out==b or b in out.parents:raise RuntimeError("receipt directory must be outside bundle")
    manifest=json.loads((b/"manifest.json").read_text())
    if manifest["format"]!="wormhole-native-smoke-v1" or manifest["backend"]!=a.backend or manifest["revision"]!=a.revision or manifest["title_execution_authorized"] is not False:
        raise RuntimeError("bundle identity mismatch")
    expected={"native-host","d3d12_xs_native.dll","xbox-native-guest.exe","pe-imports.txt"}
    if set(manifest["files"])!=expected:raise RuntimeError("unexpected bundle entries")
    for name,digest in manifest["files"].items():
        file=b/name
        if file.is_symlink() or not file.is_file() or hashlib.sha256(file.read_bytes()).hexdigest()!=digest:raise RuntimeError("bundle hash mismatch: "+name)
    if (b/"d3d12_xs.dll").exists() or (b/"xmem.dll").exists():raise RuntimeError("unexpected reference/fake provider in smoke bundle")
    out.mkdir(parents=True,exist_ok=False)
    env=dict(os.environ,WINEPREFIX=str(out/"wine-prefix"),WINEARCH="win64",WINEDEBUG="-all",
        VK_LAYER_ENABLES="VK_VALIDATION_FEATURE_ENABLE_SYNCHRONIZATION_VALIDATION_EXT")
    for key in ("WORMHOLE_NATIVE_COMPUTE","WORMHOLE_NATIVE_GRAPHICS","WORMHOLE_NATIVE_ASYNC_COPY","WORMHOLE_NATIVE_PRESENT","WORMHOLE_REQUIRE_CPU","WORMHOLE_REQUIRE_DEVICE_ID","WORMHOLE_NATIVE_PORT","WORMHOLE_NATIVE_TOKEN","WORMHOLE_NATIVE_ARENA"):
        env.pop(key,None)
    cmd=[sys.executable,str(pathlib.Path(__file__).with_name("test_pe_rpc.py")),"--host",str(b/"native-host"),"--guest",str(b/"xbox-native-guest.exe"),"--shaders",str(b),"--out",str(out/"execution"),"--wine",a.wine,
         "--marker","V06D XBOX ABI PASS factory=1 copy_bytes=64 fence64=1 rejected_copy=1","--guest-marker","V06K XBOX COMMITTED PASS bytes=64 allocation_info=196608 invalid_rejected=1","--host-marker","V06M ARENA UPLOAD bytes=64"]
    if a.software:env["WORMHOLE_REQUIRE_CPU"]="1"
    else:
        env["WORMHOLE_REQUIRE_DEVICE_ID"]=a.device;cmd+=["--require-device",a.device]
    subprocess.run(cmd,env=env,check=True)
    receipt={"passed":True,"scope":"synthetic_native_launcher","backend":a.backend,"revision":a.revision,"device":a.device,"software":a.software,
             "title_execution_authorized":False,"manifest_sha256":hashlib.sha256((b/"manifest.json").read_bytes()).hexdigest(),
             "logs":{n:hashlib.sha256((out/"execution"/n).read_bytes()).hexdigest() for n in ("host.log","guest.log")}}
    (out/"receipt.json").write_text(json.dumps(receipt,indent=2)+"\n")
    print("V06T LAUNCHER PASS backend=native-vulkan")
if __name__=="__main__":main()
