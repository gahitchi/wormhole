#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Replay exact locally captured title pipeline creation requests.

No fixture generation, shader substitution, title asset upload, or draw claims.
The same native-host provider/JIT/library path processes the original wire.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import socket
import stat
import struct
import subprocess
import time

MAGIC = b"WHPC1\0\0\0"
OPS = {23,35,39,67,71,93,100,102,104,107,112}
MAX_BODY = 3*1024*1024+4096
MAX_REPLY = 16*1024*1024
MAX_TOTAL = 256*1024*1024

def require(condition, message):
    if not condition:
        raise RuntimeError(message)

def load(path):
    meta=path.lstat()
    require(stat.S_ISREG(meta.st_mode) and not meta.st_mode & 0o077,
            "capture must be a private regular file")
    require(20<meta.st_size<=20+MAX_BODY, "capture extent")
    with path.open("rb") as stream:
        raw=stream.read(21+MAX_BODY)
    require(len(raw)==meta.st_size and raw[:8]==MAGIC, "capture header")
    mask,op,n=struct.unpack_from("<3I",raw,8)
    require(op in OPS and n==len(raw)-20, "capture opcode or length")
    digest=hashlib.sha256(raw).hexdigest()
    require(path.name==digest+".whpc", "capture identity mismatch")
    return digest,mask,op,raw[20:]

def word(raw,offset):
    require(0<=offset<=len(raw)-4,"truncated pipeline state")
    return struct.unpack_from("<I",raw,offset)[0]

def shader_parts(op,body):
    # These are the same fixed protocol offsets as native-host dispatch.
    if op in (35,71):
        start,roles=0,("root","cs")
    elif op in (23,39,67,93,100,102,104,107,112):
        roles=("root","vs","ps")
        if op==23: start=0
        elif op==39: start=4
        elif op==67: start=8
        elif op==93: start=44
        elif op in (100,102): start=48+word(body,44)
        elif op==104: start=104+word(body,100)
        else:
            offset=36 if op==112 else 0
            count=word(body,offset)
            require((1 if op==112 else 2)<=count<=8,"invalid attachment count")
            start=offset+108+36*(count-1)+word(body,offset+104)
    else:
        raise RuntimeError("unsupported pipeline opcode")
    request=body[start:]
    n=len(roles)
    require(len(request)>=4*n,"truncated shader lengths")
    lengths=struct.unpack_from("<"+"I"*n,request)
    require(all(0<size<=1024*1024 for size in lengths) and 4*n+sum(lengths)==len(request),
            "invalid exact shader extents")
    at=4*n
    parts=[]
    for role,size in zip(roles,lengths):
        blob=request[at:at+size]
        parts.append((role,blob))
        at+=size
    return parts

def describe_container(blob):
    # Structural inventory only. Unknown chunks are retained in the original
    # bytes and are not interpreted as instructions or a valid translation.
    if not blob.startswith(b"DXBC"):
        return dict(container="FSPX" if blob.startswith(b"FSPX") else "opaque")
    require(len(blob)>=32 and word(blob,20)==1 and word(blob,24)==len(blob),"DXBC envelope")
    count=word(blob,28)
    require(0<count<=4096 and 32+4*count<=len(blob),"DXBC part directory")
    spans=[];tags=[];native=[]
    for i in range(count):
        at=word(blob,32+4*i)
        require(32+4*count<=at<=len(blob)-8,"DXBC part offset")
        size=word(blob,at+4)
        end=at+8+size
        require(end<=len(blob),"DXBC part extent")
        spans.append((at,end))
        tag=blob[at:at+4]
        tags.append(tag.decode("ascii",errors="replace"))
        if tag in (b"FSPX",b"ACCC") and blob[at+8:at+12]==b"FSPX":
            native.append("FSPX")
        if tag==b"DXIL" and size>=28 and blob[at+16:at+20]==b"DXIL" and blob[at+32:at+36]==b"XDAT":
            native.append("XDAT")
    spans.sort()
    require(all(a[1]<=b[0] for a,b in zip(spans,spans[1:])),"overlapping DXBC parts")
    return dict(container="DXBC",parts=tags,native_programs=native)

def describe_record(record):
    _,_,op,body=record
    shaders=[]
    for role,blob in shader_parts(op,body):
        row=dict(role=role,bytes=len(blob),sha256=hashlib.sha256(blob).hexdigest())
        try:
            row.update(describe_container(blob))
        except RuntimeError as exc:
            row["container_error"]=str(exc)
        shaders.append(row)
    return shaders

def exact(sock, n):
    out=bytearray()
    while len(out)<n:
        chunk=sock.recv(n-len(out))
        require(chunk, "native host disconnected")
        out.extend(chunk)
    return bytes(out)

def reply(sock):
    status,n=struct.unpack("<iI",exact(sock,8))
    require(n<=MAX_REPLY, "reply extent")
    return status,exact(sock,n)

def call(sock,op,data=b""):
    sock.sendall(struct.pack("<II",op,len(data))+data)
    return reply(sock)

def replay(host,shader_dir,out,record,timeout):
    digest,mask,op,body=record
    ready=out/(digest+".ready")
    logfile=out/(digest+".log")
    env=dict(os.environ)
    env.pop("WORMHOLE_NATIVE_PIPELINE_CAPTURE_DIR",None)
    env.pop("WH_SYNTHETIC_INPUT_MAP",None)
    env.pop("WH_SYNTHETIC_JIT_WRONG_ID",None)
    env.pop("WORMHOLE_NATIVE_PRESENT",None)
    result=dict(sha256=digest,opcode=op,session_mask=mask,payload_bytes=len(body),
                status=None,descriptor_slots=None,host_exit=None)
    with logfile.open("xb") as log:
        proc=subprocess.Popen([str(host),str(ready),str(shader_dir)],env=env,
                              stdout=log,stderr=subprocess.STDOUT)
        try:
            until=time.monotonic()+min(timeout,60)
            while not ready.exists() or not ready.read_text().strip():
                require(proc.poll() is None and time.monotonic()<until,"native host did not become ready")
                time.sleep(.025)
            port,token=ready.read_text().split()
            with socket.create_connection(("127.0.0.1",int(port)),timeout=timeout) as sock:
                sock.sendall(b"WHR2"+bytes.fromhex(token))
                require(reply(sock)==(0,b""),"host authentication failed")
                status,data=call(sock,1,struct.pack("<I",mask))
                require(status==0 and not data,f"session open failed: {status}")
                status,data=call(sock,op,body)
                result["status"]=status
                if status==0:
                    require(len(data)==8,"pipeline handle extent")
                    if op in (67,93,100,102,104,107,112):
                        code,plan=call(sock,111,data)
                        if code==0:
                            require(len(plan)==513*4,"descriptor plan extent")
                            words=struct.unpack("<513I",plan)
                            require(words[0]<=128,"descriptor plan count")
                            result["descriptor_slots"]=words[0]
                    destroy=37 if op in (35,71) else 24
                    require(call(sock,destroy,data)==(0,b""),"pipeline cleanup failed")
                if status not in (-3,-4):
                    require(call(sock,2)==(0,b""),"session close failed")
            result["host_exit"]=proc.wait(timeout=timeout)
            if result["host_exit"]!=0 and result["status"]==0:
                result["error"]="host failed after pipeline creation"
        except (OSError,ValueError,RuntimeError,subprocess.TimeoutExpired) as exc:
            result["error"]=str(exc)
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
            result["host_exit"]=proc.returncode
            ready.unlink(missing_ok=True)
            ready.with_suffix(".arena").unlink(missing_ok=True)
    return result

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--capture",type=Path,required=True,help="private session directory")
    p.add_argument("--out",type=Path,required=True,help="new private local report directory")
    p.add_argument("--host",type=Path)
    p.add_argument("--shader-dir",type=Path,help="existing local shader/package directory")
    p.add_argument("--inventory-only",action="store_true")
    p.add_argument("--timeout",type=int,default=300)
    p.add_argument("--limit",type=int,default=4096)
    a=p.parse_args()
    require(1<=a.timeout<=600 and 1<=a.limit<=4096,"invalid replay bounds")
    capture=a.capture.resolve(strict=True)
    require(capture.is_dir() and not capture.stat().st_mode&0o077,"capture directory must be private")
    paths=sorted(capture.glob("*.whpc"))
    require(0<len(paths)<=4096,"no captured pipelines or count exceeded")
    require(sum(path.lstat().st_size for path in paths)<=MAX_TOTAL,"capture budget exceeded")
    if not a.inventory_only:
        require(a.host is not None and a.shader_dir is not None,"replay requires actual native host and local shader directory")
        host=a.host.resolve(strict=True)
        shader_dir=a.shader_dir.resolve(strict=True)
        require(host.is_file() and shader_dir.is_dir(),"invalid host or shader directory")
    out=a.out.resolve()
    out.mkdir(mode=0o700,parents=False,exist_ok=False)
    os.umask(0o077)
    results=[]
    for path in paths[:a.limit]:
        rec=load(path)
        if a.inventory_only:
            digest,mask,op,body=rec
            row=dict(sha256=digest,opcode=op,session_mask=mask,payload_bytes=len(body))
        else:
            row=replay(host,shader_dir,out,rec,a.timeout)
        try:
            row["shaders"]=describe_record(rec)
        except RuntimeError as exc:
            row["inventory_error"]=str(exc)
        results.append(row)
        print(json.dumps(row,separators=(",",":")),flush=True)
    unique_shaders={}
    for row in results:
        for shader in row.get("shaders",[]):
            unique_shaders[(shader["role"],shader["sha256"])]=shader
    report=dict(unique_shader_blobs=len(unique_shaders),shader_inventory=list(unique_shaders.values()),scope="local_exact_pipeline_wire_replay" if not a.inventory_only else "local_exact_pipeline_inventory",
                source_provenance="local_capture_not_independently_authenticated_as_retail",
                captured=len(paths),processed=len(results),inventory_only=a.inventory_only,
                accepted=sum(r.get("status")==0 and r.get("host_exit")==0 and "error" not in r for r in results),
                rejected=sum(r.get("status") is not None and r["status"]!=0 for r in results),
                errors=sum("error" in r for r in results),draws_verified=0,gameplay_verified=False,
                results=results)
    (out/"receipt.json").write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps({k:v for k,v in report.items() if k not in ("results","shader_inventory")},indent=2))
    return 0 if a.inventory_only or report["accepted"]==report["processed"] else 1

if __name__=="__main__":
    raise SystemExit(main())
