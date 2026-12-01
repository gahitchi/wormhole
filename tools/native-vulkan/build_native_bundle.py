#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Build a revision-pinned isolated native runtime smoke bundle.
No game files, reference provider replacement or dependency installation.
"""
import argparse,hashlib,json,os,pathlib,shutil,subprocess
ROOT=pathlib.Path(__file__).resolve().parents[2]
CRATE=ROOT/"crates/wormhole-vulkan"
def run(args,**kw):
    subprocess.run([str(x) for x in args],check=True,**kw)
def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()
def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--revision",required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--cargo-target",type=pathlib.Path)
    a=p.parse_args()
    revision=subprocess.check_output(["git","-C",str(ROOT),"rev-parse","HEAD"],text=True).strip()
    if revision!=a.revision:raise RuntimeError("checkout identity mismatch")
    run(["git","-C",ROOT,"diff","--quiet"]);run(["git","-C",ROOT,"diff","--cached","--quiet"])
    out=a.out.resolve()
    out.mkdir(parents=True,exist_ok=False)
    target=a.cargo_target.resolve() if a.cargo_target else out/"build-target"
    env=dict(os.environ,CARGO_TARGET_DIR=str(target))
    run(["cargo","+1.85.1","build","--locked","--release","--bin","native-host"],cwd=CRATE,env=env)
    shutil.copy2(target/"release/native-host",out/"native-host")
    fixture=CRATE/"fixtures"
    cc="x86_64-w64-mingw32-gcc"
    run([cc,"-std=c11","-O2","-Wall","-Wextra","-Werror","-Wno-misleading-indentation","-shared",fixture/"xbox-native-provider.c",fixture/"rpc-client.c",fixture/"xmem-backing.c","-lws2_32","-luuid","-o",out/"d3d12_xs_native.dll"])
    run([cc,"-std=c11","-O2","-Wall","-Wextra","-Werror",fixture/"xbox-native-guest.c","-luuid","-o",out/"xbox-native-guest.exe"])
    imports=subprocess.check_output(["x86_64-w64-mingw32-objdump","-p",str(out/"d3d12_xs_native.dll")],text=True)
    (out/"pe-imports.txt").write_text(imports)
    dlls=[l.split("DLL Name:")[1].strip().lower() for l in imports.splitlines() if "DLL Name:" in l]
    if any(n in ("d3d12.dll","dxgi.dll","d3d12_xs.dll") for n in dlls):raise RuntimeError("unexpected graphics provider import")
    files=["native-host","d3d12_xs_native.dll","xbox-native-guest.exe","pe-imports.txt"]
    manifest={"format":"wormhole-native-smoke-v1","backend":"native-vulkan","revision":revision,"title_execution_authorized":False,"files":{name:sha(out/name) for name in files},"imports":dlls}
    (out/"manifest.json").write_text(json.dumps(manifest,indent=2)+"\n")
    if a.cargo_target is None:shutil.rmtree(target)
    print("V06T BUNDLE PASS revision="+revision)
if __name__=="__main__":main()
