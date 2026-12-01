#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Build a separately pinned Apache-licensed decoder; no title inputs."""
import argparse,hashlib,io,json,pathlib,shutil,subprocess,tarfile
PIN="6e2c5dab406139014ed3f710151de023519c4265"
TREE="2973743849ba6563dbd3772cbcd8ddc889ada884"
DXBC="34f360cbd9a4370bdb27c7a3df3509a0a1ebbe72"
TOOLCHAIN="1.95.0"
def git(repo,*args):
    return subprocess.check_output(["git","-C",str(repo),*args])
def sha(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()
def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--source",type=pathlib.Path,required=True);p.add_argument("--out",type=pathlib.Path,required=True);a=p.parse_args()
    source,out=a.source.resolve(),a.out.resolve()
    if source==out or source in out.parents:raise ValueError("output inside source")
    if git(source,"rev-parse",PIN+"^{tree}").decode().strip()!=TREE or git(source,"rev-parse",PIN+":runtime/dxbc").decode().strip()!=DXBC:raise RuntimeError("pinned TuxBox source mismatch")
    data=git(source,"archive","--format=tar",PIN,"runtime/dxbc","LICENSE")
    if len(data)>32*1024*1024:raise RuntimeError("archive budget")
    out.mkdir(parents=True,exist_ok=False);upstream=out/"upstream";upstream.mkdir()
    with tarfile.open(fileobj=io.BytesIO(data)) as archive:
        for member in archive.getmembers():
            path=pathlib.PurePosixPath(member.name)
            if path.is_absolute() or ".." in path.parts or not(member.isfile() or member.isdir()) or not(path.parts in [("runtime",),("LICENSE",)] or path.parts[:2]==("runtime","dxbc")):
                raise RuntimeError("invalid upstream archive member")
        archive.extractall(upstream,filter="data")
    template=pathlib.Path(__file__).with_name("xdat-helper")
    for f in ("Cargo.toml","Cargo.lock"):
        shutil.copyfile(template/f,out/f)
    (out/"src").mkdir();shutil.copyfile(template/"main.rs",out/"src/main.rs")
    subprocess.run(["cargo","+"+TOOLCHAIN,"build","--locked","--release","--manifest-path",str(out/"Cargo.toml")],check=True,timeout=600)
    binary=out/"target/release/native-xdat-inspect"
    (out/"build-receipt.json").write_text(json.dumps({"pin":PIN,"tree":TREE,"dxbc_tree":DXBC,"toolchain":TOOLCHAIN,"binary_sha256":sha(binary),"lock_sha256":sha(out/"Cargo.lock"),"adapter_sha256":sha(out/"src/main.rs"),"license":sha(upstream/"LICENSE")},indent=2)+"\n")
    print("V06 XDAT DECODER BUILD PASS")
if __name__=="__main__":main()
