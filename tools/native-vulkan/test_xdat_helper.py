#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Independent synthetic XDAT/XBCH/FSSM records and negative controls."""
import argparse,json,pathlib,struct,subprocess,tempfile,zlib
def words(*v):return struct.pack("<"+"I"*len(v),*v)
def fssm(code,threads=(64,1,1),extra=b""):
    # Layout 6, compute slot 11. No entry-name record. LDS 0.
    image=bytearray(232)
    struct.pack_into("<13Q",image,0,6,*([0xdeadbeefdeadbeef]*11),104)
    payload=code+extra+words(0xbf9f0000)
    struct.pack_into("<2Q",image,104,232,len(payload))
    struct.pack_into("<4I",image,216,0,*threads)
    image.extend(payload)
    return b"FSSM"+struct.pack("<IQ",0x101,len(image))+image
def container(records,psv=True,extra_compressed=b""):
    sections=[]
    for r in records:
        compressed=zlib.compress(r)+extra_compressed
        sections.append(b"XBCH"+struct.pack("<IQQ",3,len(compressed),len(r))+compressed)
    start=12+12*len(sections);directory=bytearray()
    for section in sections:
        directory.extend(words(13,start+24,len(section)));start+=len(section)
    xdat=b"XDAT"+words(len(sections),36)+directory+b"".join(sections)
    xdat+=bytes((-len(xdat))%4)
    dxil=words(0x50060,(24+len(xdat))//4)+b"DXIL"+words(0,0,0)+xdat
    parts=[b"DXIL"+words(len(dxil))+dxil]
    if psv:
        runtime=bytearray(48);runtime[24]=5;struct.pack_into("<3I",runtime,36,64,1,1)
        body=words(48)+runtime;parts.append(b"PSV0"+words(len(body))+body)
    at=32+len(parts)*4;offsets=[]
    for part in parts:offsets.append(at);at+=len(part)
    return b"DXBC"+bytes(16)+words(1,at,len(parts),*offsets)+b"".join(parts)
def main():
    p=argparse.ArgumentParser();p.add_argument("--inspector",type=pathlib.Path,required=True);p.add_argument("--out",type=pathlib.Path,required=True);a=p.parse_args()
    a.out.mkdir(parents=True,exist_ok=False)
    # A branch skips an early endpgm and reaches a later one; data and padding
    # are not executable instructions. Two variants must remain distinct.
    code=words(0xbf820001,0xbf810000,0xbf810000)
    data=words(0xdeadbeef)
    good=fssm(code,extra=data);other=fssm(words(0xbf810000))
    path=a.out/"input.dxbc";path.write_bytes(container([good,other]))
    dest=a.out/"decoded"
    subprocess.run([str(a.inspector.resolve()),str(path),str(dest)],check=True,timeout=30)
    m=json.loads((dest/"manifest.json").read_text())
    assert m["stage"]==5 and len(m["variants"])==2 and all(r["threads"]==[64,1,1] for r in m["variants"])
    assert (dest/"0.isa.bin").read_bytes()==code and (dest/"0.data.bin").read_bytes()==code+data
    assert (dest/"1.isa.bin").read_bytes()==words(0xbf810000)
    for i,bad in enumerate([container([good],extra_compressed=b"X"),container([fssm(code,(32,1,1))]),container([good])[:-1],container([fssm(words(0xbf82007f,0xbf810000))])]):
        source=a.out/f"bad-{i}.dxbc";source.write_bytes(bad);out=a.out/f"rejected-{i}"
        r=subprocess.run([str(a.inspector.resolve()),str(source),str(out)],capture_output=True,timeout=30)
        assert r.returncode!=0 and not out.exists(),f"negative control {i} accepted"
    print("V06 XDAT PASS variants=2 executable_bytes=12 data_bytes=16 rejected=4")
if __name__=="__main__":main()
