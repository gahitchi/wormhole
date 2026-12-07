#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Qualify normalized native sparse transport; no game assets or Xbox aliases."""
import argparse
import os
from pathlib import Path
import socket
import struct
import subprocess
import tempfile
import time
from qualify_depth_storage_rpc import rpc, response

def control(sock, cmd, payload=b"", expected=0, size=0, version=1):
    return rpc(sock, 125, struct.pack("<II", version, cmd)+payload, expected, size)

def retail(sock, cmd, payload=b"", expected=0, size=0, version=1):
    return rpc(sock, 129, struct.pack("<II", version, cmd)+payload, expected, size)

def run(host, disabled, device):
    with tempfile.TemporaryDirectory(prefix="wh-sparse-rpc.") as tmp:
        root=Path(tmp); ready=root/"ready"; log=root/"host.log"
        env={k:v for k,v in os.environ.items() if not k.startswith("WORMHOLE_")}
        env["WORMHOLE_NATIVE_TEST_MEMORY_ACCOUNTING"]="1"
        if disabled:
            env["WORMHOLE_REQUIRE_CPU"]="1"
        else:
            env.update(WORMHOLE_REQUIRE_DEVICE_ID=device, WORMHOLE_NATIVE_SPARSE_IMAGES="1",
                       WORMHOLE_NATIVE_SPARSE_IMAGE_POOLS="1", WORMHOLE_NATIVE_SPARSE_IMAGE_CONTROL="1",
                       WORMHOLE_NATIVE_XBOX_SPARSE_TEXTURES="1",
                       WORMHOLE_NATIVE_RUNTIME_BUDGET_MIB="128")
        with log.open("w") as stream:
            proc=subprocess.Popen([str(host),str(ready),str(root)],env=env,stdout=stream,stderr=subprocess.STDOUT)
            try:
                deadline=time.monotonic()+20
                while not ready.exists() or not ready.read_text().endswith("\n"):
                    if proc.poll() is not None or time.monotonic()>deadline:
                        raise RuntimeError("native host startup failed")
                    time.sleep(.025)
                port,token=ready.read_text().split()
                with socket.create_connection(("127.0.0.1",int(port)),timeout=30) as sock:
                    sock.sendall(b"WHR2"+bytes.fromhex(token));response(sock)
                    rpc(sock,1,struct.pack("<I",0))
                    desc=struct.pack("<5I",512,512,1,1,28)
                    if disabled:
                        control(sock,1,desc,expected=-1)
                        retail(sock,1,desc,expected=-1)
                    else:
                        control(sock,1,desc,expected=-1,version=2)
                        control(sock,1,desc+b"\0",expected=-1)
                        image=struct.unpack("<Q",control(sock,1,desc,size=8))[0]
                        geometry=struct.unpack("<13Q",control(sock,2,struct.pack("<Q",image),size=104))
                        assert geometry[:5]==(512,512,1,1,1)
                        assert geometry[5]*2<=512 and geometry[6]<=512
                        block=geometry[7]
                        assert block==geometry[5]*geometry[6]*4
                        staging=struct.unpack("<Q",rpc(sock,10,struct.pack("<Q",4*block),size=8))[0]
                        a=bytes([0x19])*block; b=bytes([0x73])*block
                        rpc(sock,11,struct.pack("<QQ",staging,0)+a+b)
                        def bind(x,resident):
                            return struct.pack("<Q6I",image,0,0,0,x,0,resident)
                        def transfer(x,offset,upload):
                            return struct.pack("<3Q6I",image,staging,offset,0,0,x,0,upload,0)
                        control(sock,3,bind(0,1)*2,expected=-1)
                        first=struct.unpack("<Q",control(sock,3,bind(0,1)+bind(1,1),size=8))[0]
                        control(sock,4,transfer(0,0,1)+transfer(1,4*block,0),expected=-1)
                        second=struct.unpack("<Q",control(sock,4,transfer(0,0,1)+transfer(1,block,1)+
                            transfer(0,2*block,0)+transfer(1,3*block,0),size=8))[0]
                        assert second==first+1
                        assert rpc(sock,12,struct.pack("<QQI",staging,2*block,2*block),size=2*block)==a+b
                        third=struct.unpack("<Q",control(sock,3,bind(0,0)+bind(1,0),size=8))[0]
                        assert third==second+1
                        rpc(sock,33,struct.pack("<Q",third))
                        # Independent explicit heap ownership through the
                        # actual RPC; mapped memory must not be reallocated.
                        heap=struct.unpack("<Q",control(sock,6,struct.pack("<QQ",image,4*block),size=8))[0]
                        other=struct.unpack("<Q",control(sock,1,desc,size=8))[0]
                        def explicit(resource, h, offset, x=0):
                            return struct.pack("<3Q4I",resource,h,offset,0,0,x,0)
                        control(sock,8,explicit(image,heap,0)+explicit(other,heap,0),expected=-1)
                        control(sock,8,explicit(image,heap,1),expected=-1)
                        mapped=struct.unpack("<Q",control(sock,8,explicit(image,heap,0)+
                            explicit(other,heap,block),size=8))[0]
                        assert mapped==third+1
                        control(sock,7,struct.pack("<Q",heap),expected=-1)
                        control(sock,3,bind(0,0),expected=-1)
                        assert struct.unpack("<Q",control(sock,8,explicit(image,heap,0),size=8))[0]==mapped
                        upload=struct.unpack("<Q",control(sock,4,transfer(0,0,1)+transfer(0,2*block,0),size=8))[0]
                        assert upload==mapped+1
                        assert rpc(sock,12,struct.pack("<QQI",staging,2*block,block),size=block)==a
                        control(sock,8,explicit(other,heap,0),expected=-1)
                        control(sock,8,explicit(image,0,0),size=8)
                        control(sock,8,explicit(other,heap,0),size=8)
                        control(sock,5,struct.pack("<Q",other))
                        control(sock,7,struct.pack("<Q",heap))
                        control(sock,7,struct.pack("<Q",heap),expected=-1)
                        control(sock,5,struct.pack("<Q",image))
                        control(sock,2,struct.pack("<Q",image),expected=-1)
                        # Test a whole opaque group in the same explicit
                        # heap as an ordinary tile. Driver geometry is the
                        # only source of the required size and alignment.
                        tail_desc=struct.pack("<5I",512,512,2,10,28)
                        ti=struct.unpack("<Q",control(sock,1,tail_desc,size=8))[0]
                        tg=struct.unpack("<13Q",control(sock,2,struct.pack("<Q",ti),size=104))
                        assert tg[:4]==(512,512,2,10) and 0<tg[4]<10
                        tb,ts=tg[7],tg[10]
                        assert tb==block and ts>=tb and ts%tb==0
                        th=struct.unpack("<Q",control(sock,6,struct.pack("<QQ",ti,2*ts+2*tb),size=8))[0]
                        def region(h,offset,kind,layer=0,x=0):
                            return struct.pack("<3Q6I",ti,h,offset,kind,0,layer,x,0,0)
                        control(sock,9,region(th,0,1)+region(th,ts-tb,0),expected=-1)
                        if tg[12]:
                            control(sock,9,region(th,0,1)+region(th,ts,1,layer=1),expected=-1)
                        control(sock,9,region(th,0,1)+region(th,ts,0),size=8)
                        control(sock,7,struct.pack("<Q",th),expected=-1)
                        control(sock,9,region(th,ts-tb,0),expected=-1)
                        control(sock,3,struct.pack("<Q6I",ti,1,0,0,0,0,0),expected=-1)
                        # Last mip is a single RGBA8 texel. The same
                        # staging buffer is reused only through coherent RPC.
                        def tail_transfer(offset,upload):
                            return struct.pack("<3Q6I",ti,staging,offset,9,0,0,0,upload,0)
                        rpc(sock,11,struct.pack("<QQ",staging,0)+bytes([0xa9])*4)
                        control(sock,4,tail_transfer(0,1)+tail_transfer(tb,0),size=8)
                        assert rpc(sock,12,struct.pack("<QQI",staging,tb,4),size=4)==bytes([0xa9])*4
                        control(sock,9,region(th,ts+tb,1),size=8)
                        control(sock,4,tail_transfer(tb,0),expected=-1)
                        control(sock,9,region(0,0,1)+region(0,0,0),size=8)
                        control(sock,7,struct.pack("<Q",th))
                        control(sock,5,struct.pack("<Q",ti))
                        rpc(sock,15,struct.pack("<Q",staging))
                        # Production opcode is distinct from private managed
                        # controls. Exercise explicit mapping and real pitched
                        # transfers, including rejected unbound subresources.
                        rd=struct.pack("<5I",256,256,1,1,28)
                        retail(sock,1,rd,expected=-1,version=2)
                        ri=struct.unpack("<Q",retail(sock,1,rd,size=8))[0]
                        rg=struct.unpack("<13Q",retail(sock,2,struct.pack("<Q",ri),size=104))
                        assert rg[:5]==(256,256,1,1,1) and rg[5:8]==(128,128,65536)
                        rh=struct.unpack("<Q",retail(sock,6,struct.pack("<QQ",ri,4*65536),size=8))[0]
                        def rr(x,y,heap,at):
                            return struct.pack("<3Q6I",ri,heap,at,0,0,0,x,y,0)
                        rows=[rr(x,y,rh,(2*y+x)*65536) for y in range(2) for x in range(2)]
                        retail(sock,3,struct.pack("<Q6I",ri,0,0,0,0,0,1),expected=-1)
                        retail(sock,9,b"".join(rows[:3]),size=8)
                        pitch=1280;offset=512;size=offset+pitch*256
                        rb=struct.unpack("<Q",rpc(sock,10,struct.pack("<Q",size),size=8))[0]
                        data=bytes((i%251 for i in range(size)))
                        rpc(sock,11,struct.pack("<QQ",rb,0)+data)
                        def copy(upload,expected=0):
                            retail(sock,10,struct.pack("<3Q3I",ri,rb,offset,pitch,0,upload),expected)
                        copy(1,-1)
                        retail(sock,9,rows[3],size=8)
                        def region(upload, rect, at=1024, stride=256, expected=0):
                            retail(sock,11,struct.pack("<3Q7I",ri,rb,at,stride,0,upload,*rect),expected)
                        region(1,(0,0,4,4),expected=-1)
                        copy(1)
                        sentinel=bytes([0xa5])*size
                        rpc(sock,11,struct.pack("<QQ",rb,0)+sentinel)
                        copy(0)
                        actual=rpc(sock,12,struct.pack("<QQI",rb,0,size),size=size)
                        want=bytearray(sentinel)
                        for y in range(256):
                            at=offset+y*pitch;want[at:at+1024]=data[at:at+1024]
                        assert actual==want
                        patch=bytes((17+i%53 for i in range(8*256)))
                        rpc(sock,11,struct.pack("<QQ",rb,1024)+patch)
                        region(1,(124,124,8,8))
                        region(1,(255,255,8,8),expected=-1)
                        rpc(sock,11,struct.pack("<QQ",rb,0)+sentinel)
                        copy(0)
                        for y in range(8):
                            at=offset+(124+y)*pitch+124*4
                            want[at:at+32]=patch[y*256:y*256+32]
                        assert rpc(sock,12,struct.pack("<QQI",rb,0,size),size=size)==want
                        rpc(sock,11,struct.pack("<QQ",rb,0)+sentinel)
                        region(0,(124,124,8,8))
                        got=rpc(sock,12,struct.pack("<QQI",rb,1024,len(patch)),size=len(patch))
                        for y in range(8):
                            assert got[y*256:y*256+32]==patch[y*256:y*256+32]
                            assert got[y*256+32:(y+1)*256]==bytes([0xa5])*224
                        print("V07 SPARSE_REGION_RPC PASS cross_tiles=1 offset=1 unchanged=1 padding=1 bounds=1")
                        # A distinct sparse destination; no linear buffer participates in the copy.
                        di=struct.unpack("<Q",retail(sock,1,rd,size=8))[0]
                        dh=struct.unpack("<Q",retail(sock,6,struct.pack("<QQ",di,4*65536),size=8))[0]
                        drows=[struct.pack("<3Q6I",di,dh,(2*y+x)*65536,0,0,0,x,y,0)
                               for y in range(2) for x in range(2)]
                        retail(sock,9,b"".join(drows[:3]),size=8)
                        def image_copy(ds,ss,rect,xy,expected=0):
                            retail(sock,12,struct.pack("<2Q8I",di,ri,ds,ss,*rect,*xy),expected)
                        image_copy(0,0,(0,0,256,256),(0,0),-1)
                        retail(sock,9,drows[3],size=8)
                        image_copy(0,0,(124,124,8,8),(4,4),-1)
                        image_copy(0xffffffff,0xffffffff,(0,0,0,0),(0,0))
                        rpc(sock,11,struct.pack("<QQ",rb,0)+sentinel)
                        retail(sock,10,struct.pack("<3Q3I",di,rb,offset,pitch,0,0))
                        assert rpc(sock,12,struct.pack("<QQI",rb,0,size),size=size)==want
                        image_copy(0,0,(124,124,8,8),(4,4))
                        for y in range(8):
                            at=offset+(4+y)*pitch+16
                            want[at:at+32]=patch[y*256:y*256+32]
                        rpc(sock,11,struct.pack("<QQ",rb,0)+sentinel)
                        retail(sock,10,struct.pack("<3Q3I",di,rb,offset,pitch,0,0))
                        assert rpc(sock,12,struct.pack("<QQI",rb,0,size),size=size)==want
                        dense=struct.unpack("<Q",rpc(sock,20,struct.pack("<4I",256,256,28,0),size=8))[0]
                        def mixed(dst,src,rect=(0,0,256,256),xy=(0,0),expected=0):
                            retail(sock,12,struct.pack("<2Q8I",dst,src,0,0,*rect,*xy),expected)
                        mixed(ri,dense,expected=-1)
                        mixed(dense,di,(124,124,8,8),(12,16))
                        def dense_read(rect):
                            x,y,w,h=rect
                            packed=x|(y<<16)|(w<<32)|(h<<48)
                            rpc(sock,21,struct.pack("<6Q",16,dense,rb,offset,pitch,packed))
                        rpc(sock,11,struct.pack("<QQ",rb,0)+sentinel)
                        dense_read((12,16,8,8))
                        got=rpc(sock,12,struct.pack("<QQI",rb,offset,8*pitch),size=8*pitch)
                        for y in range(8):
                            assert got[y*pitch:y*pitch+32]==patch[y*256:y*256+32]
                            assert got[y*pitch+32:(y+1)*pitch]==bytes([0xa5])*(pitch-32)
                        mixed(ri,dense,expected=-1)
                        mixed(dense,di)
                        mixed(ri,dense)
                        rpc(sock,11,struct.pack("<QQ",rb,0)+sentinel)
                        copy(0)
                        assert rpc(sock,12,struct.pack("<QQI",rb,0,size),size=size)==want
                        rpc(sock,22,struct.pack("<Q",dense))
                        print("V07 MIXED_IMAGE_COPY_RPC PASS directions=2 partial=1 provenance=1 full=1 cleanup=1")
                        retail(sock,5,struct.pack("<Q",di))
                        retail(sock,7,struct.pack("<Q",dh))
                        print("V07 SPARSE_IMAGE_COPY_RPC PASS native=1 full=1 offset=1 hole_reject=1 undefined_reject=1 cleanup=1")
                        retail(sock,7,struct.pack("<Q",rh),expected=-1)
                        retail(sock,5,struct.pack("<Q",ri))
                        retail(sock,7,struct.pack("<Q",rh))
                        rpc(sock,15,struct.pack("<Q",rb))
                        print("V07 RESERVED_TEXTURE_RPC PASS pitched=1 map=1 rollback=1 padding=1 cleanup=1")
                    rpc(sock,2)
                if proc.wait(timeout=30)!=0:
                    raise RuntimeError("native host returned failure")
            except Exception:
                print(log.read_text(errors="replace"))
                raise
            finally:
                if proc.poll() is None:
                    proc.kill();proc.wait()
        print("CORE SPARSE_IMAGE_RPC_DISABLED PASS" if disabled else
              "CORE SPARSE_IMAGE_RPC PASS geometry=1 mapping=2 transfers=4 readback=1 stale=1 cleanup=1 explicit_heap=1 explicit_tail=1")

def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("--host",required=True,type=Path)
    parser.add_argument("--device")
    parser.add_argument("--disabled",action="store_true")
    args=parser.parse_args()
    if args.disabled==bool(args.device):
        parser.error("select either --disabled or --device")
    run(args.host.resolve(),args.disabled,args.device)

if __name__=="__main__":
    main()
