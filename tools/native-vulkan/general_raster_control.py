#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Synthetic shader inputs; no game data required."""
import argparse
import json
import os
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
PS2 = """#version 450
layout(set=3,binding=0,std430) readonly buffer Root {
    vec4 positions[3];
    vec4 rgba;
} root;
layout(location=0) out vec4 color;
void main() { color = root.rgba.grba; }
"""

def compile_module(directory, name, source):
    path = directory / name
    path.write_text(source)
    module = path.with_suffix(path.suffix + ".spv")
    subprocess.run(["glslangValidator", "-V", "--target-env", "vulkan1.2",
                    "-o", str(module), str(path)], check=True)
    subprocess.run(["spirv-val", "--target-env", "vulkan1.2", str(module)], check=True)
    return module

def assert_spirv_capability(module, capability):
    raw=module.read_bytes()
    words=struct.unpack("<"+"I"*(len(raw)//4),raw)
    i=5
    while i<len(words):
        count=words[i]>>16
        if not count or i+count>len(words):
            raise RuntimeError("invalid SPIR-V instruction extent")
        if words[i]&65535==17 and count==2 and words[i+1]==capability:
            return
        i+=count
    raise RuntimeError(f"fixture lacks expected SPIR-V capability {capability}")

def root_file(directory, space, register, visibility=0):
    # DXBC envelope carrying an RTS0 v1.1 root SRV.
    words = [0x43425844, 0, 0, 0, 0, 1, 92, 1, 36,
             0x30535452, 48, 2, 1, 24, 0, 48, 0,
             3, visibility, 36, register, space, 0]
    root = directory / "root.dxbc"
    root.write_bytes(struct.pack("<23I", *words))
    return root

def mixed_root_file(directory, space, register, uniform_space, uniform_register):
    # Two distinct root addresses: SRV visible to VS/PS, CBV visible to PS.
    words = [0x43425844, 0, 0, 0, 0, 1, 116, 1, 36,
             0x30535452, 72, 2, 2, 24, 0, 72, 1,
             3, 0, 48, 2, 5, 60,
             register, space, 0, uniform_register, uniform_space, 0]
    root = directory / "mixed-root.dxbc"
    root.write_bytes(struct.pack("<29I", *words))
    return root

def qualify_input_rpc(directory, host, root, vs, ps, env, guest_layout=None, sparse_input=False, mrt_ps=None, table_ps=None, table_root=None, sampler_ps=None, sampler_root=None, array_ps=None, array_root=None, indexed_ps=None, nonuniform_ps=None, nonuniform_texture_ps=None, uav_ps=None, uav_root=None, wide_mrt=None):
    """Use the authenticated production transport, not the internal Store API."""
    import socket
    import time
    ready = directory / "input-rpc.ready"
    log = directory / "input-rpc-render.log"
    native = pathlib.Path(host).with_name("native-host")
    env=dict(env,WH_SYNTHETIC_INPUT_MAP="1")
    if sparse_input:
        env["WORMHOLE_NATIVE_SPARSE_BUFFERS"]="1"
    nonuniform_draws=nonuniform_unsupported=0
    with log.open("wb") as output:
        child = subprocess.Popen([str(native), str(ready.resolve()), str(directory.resolve())],
                                 stdout=output, stderr=subprocess.STDOUT, env=env)
        try:
            until = time.monotonic() + 30
            while not ready.exists() or not ready.read_text().strip():
                if child.poll() is not None or time.monotonic() >= until:
                    raise RuntimeError("native input RPC did not become ready")
                time.sleep(0.02)
            port, token = ready.read_text().split()
            with socket.create_connection(("127.0.0.1", int(port)), timeout=30) as sock:
                def exact(n):
                    data = bytearray()
                    while len(data) < n:
                        chunk = sock.recv(n-len(data))
                        if not chunk:
                            raise RuntimeError("unexpected input RPC EOF")
                        data.extend(chunk)
                    return bytes(data)
                def reply(expected=0):
                    status, size = struct.unpack("<iI", exact(8))
                    if status != expected or size > 16*1024*1024:
                        raise RuntimeError(f"input RPC status {status}, expected {expected}, size {size}")
                    return exact(size)
                def call(op, payload=b"", expected=0):
                    sock.sendall(struct.pack("<II",op,len(payload))+payload)
                    return reply(expected)
                def handle(op, payload):
                    return struct.unpack("<Q",call(op,payload))[0]
                sock.sendall(b"WHR2"+bytes.fromhex(token))
                reply()
                call(1,struct.pack("<I",34))
                blobs=[p.read_bytes() for p in (root,vs,ps)]
                shaders=struct.pack("<III",*(len(b) for b in blobs))+b"".join(blobs)
                spec=struct.pack("<21I",4,2,3,0,12,0,1,8,1,0,0,0,16,1,0,8,28,2,1,0,16)
                state=struct.pack("<11I",28,0,0,15,0,0,0,0,0,0,0)
                create=state+struct.pack("<I",len(spec))+spec+shaders
                call(100,state+struct.pack("<I",len(spec)+1)+spec+shaders,expected=-1)
                explicit=handle(100,create)
                # Declaration order intentionally differs from translated locations.
                # Case is insensitive; semantic indices and append offsets are exact.
                named=struct.pack("<9I",4,2,3,0,12,0,1,8,1)
                def element(name,index,slot,offset,fmt):
                    raw=name.encode("ascii")
                    return struct.pack("<5I64s",index,slot,offset,fmt,len(raw),raw)
                named+=element("instanceOffset",3,1,0,16)
                named+=element("position",0,0,0,16)
                named+=element("color",7,0,0xffffffff,28)
                if guest_layout is not None:
                    actual=guest_layout.read_bytes()
                    if actual!=named:
                        raise RuntimeError("guest C and host named-layout wire differ")
                    named=actual
                def named_create(spec):
                    return state+struct.pack("<I",len(spec))+spec+shaders
                call(102,named_create(named.replace(b"position",b"unknown_")),expected=-1)
                call(102,named_create(named[:-1]),expected=-1)
                wrong=bytearray(named)
                struct.pack_into("<I",wrong,36,99)
                call(102,named_create(wrong),expected=-1)
                named_pipeline=handle(102,named_create(named))
                template=bytearray(named)
                struct.pack_into("<I",template,16,0)
                struct.pack_into("<I",template,28,0)
                template=handle(102,named_create(template))
                def specialize(topology, rows, expected=0):
                    body=struct.pack("<QII",template,topology,len(rows))
                    body+=b"".join(struct.pack("<II",slot,stride) for slot,stride in rows)
                    return call(103,body,expected)
                for topology, rows in [(2,[(0,12),(1,8)]),(4,[(0,12),(0,8)]),
                                       (4,[(0,12),(7,8)]),(4,[(0,4),(1,8)]),(4,[(0,12)])]:
                    specialize(topology,rows,expected=-1)
                pipeline=struct.unpack("<Q",specialize(4,[(1,8),(0,12)]))[0]
                strip=struct.unpack("<Q",specialize(5,[(0,12),(1,8)]))[0]
                # Independent handles must survive release of their template.
                for ident in (explicit,named_pipeline,template,strip):
                    call(24,struct.pack("<Q",ident))
                image=handle(20,struct.pack("<III",8,8,28))
                vertices=handle(10,struct.pack("<Q",60))
                instances=handle(10,struct.pack("<Q",24))
                indices=handle(10,struct.pack("<Q",16))
                readback=handle(10,struct.pack("<Q",256))
                vb=bytes(12)+b"".join(struct.pack("<ff4B",x,y,255,0,0,255)
                        for x,y in [(-1,-1),(0,-1),(-1,1),(0,1)])
                ib=struct.pack("<8H",99,99,0,1,2,2,1,3)
                for ident,data in [(vertices,vb),(instances,bytes(8)+struct.pack("<4f",0,0,1,0)),(indices,ib)]:
                    call(11,struct.pack("<QQ",ident,0)+data)
                one=0x3f800000
                call(21,struct.pack("<6Q",1,image,0,0,one,one))
                head=struct.pack("<QQ8I3Q",image,pipeline,6,2,2,0,2,0,57,0,indices,0,16)
                rows=struct.pack("<II3Q",0,0,vertices,12,48)+struct.pack("<II3Q",1,0,instances,8,16)
                call(101,head+rows[:-1],expected=-1)
                call(101,head+struct.pack("<II3Q",0,0,vertices,12,47)+rows[32:],expected=-1)
                call(101,head+rows)
                call(21,struct.pack("<6Q",2,image,readback,0,32,0))
                pixels=call(12,struct.pack("<QQI",readback,0,256))
                expected=(bytes([255,0,0,255])*4+bytes([0,255,0,255])*4)*8
                if pixels!=expected:
                    raise RuntimeError("input RPC pixel mismatch")
                # Put input resources at distinct offsets in one native heap.
                # Close the heap handle before drawing; its placed views own
                # the backing until the last view retires.
                heap=handle(25,struct.pack("<Q",3*65536))
                pv=handle(27,struct.pack("<3Q",heap,65536,60))
                pi=handle(27,struct.pack("<3Q",heap,131072,16))
                po=handle(27,struct.pack("<3Q",heap,0,24))
                call(26,struct.pack("<Q",heap))
                # Selected indices begin at byte 2, not a 4-byte boundary.
                # Negative base vertex is needed to address the correct four
                # vertices. The unselected leading/trailing indices are invalid.
                call(11,struct.pack("<QQ",indices,0)+struct.pack("<8H",99,1,2,3,3,2,4,99))
                call(16,b"".join(struct.pack("<5Q",src,0,dst,0,size)
                    for src,dst,size in [(vertices,pv,60),(indices,pi,16),(instances,po,24)]))
                placed_rows=struct.pack("<II3Q",0,0,pv,12,48)+struct.pack("<II3Q",1,0,po,8,16)
                def placed_draw(first=1,base=-1,instances_count=1,first_instance=1,index=pi):
                    return struct.pack("<QQ3Ii4I3Q",image,pipeline,6,instances_count,first,base,2,0,57,first_instance,index,0,16)+placed_rows
                call(21,struct.pack("<6Q",1,image,0,0,one,one))
                call(101,placed_draw(first_instance=2),expected=-1)
                call(101,placed_draw(base=-2),expected=-1)
                call(101,placed_draw(first=0),expected=-1)
                call(101,placed_draw(first_instance=0xffffffff,instances_count=2),expected=-1)
                # Rejections must leave the previous clear intact.
                call(21,struct.pack("<6Q",2,image,readback,0,32,0))
                if call(12,struct.pack("<QQI",readback,0,256))!=bytes([0,0,255,255])*64:
                    raise RuntimeError("rejected placed draw changed image")
                call(101,placed_draw())
                call(21,struct.pack("<6Q",2,image,readback,0,32,0))
                placed_expected=(bytes([0,0,255,255])*4+bytes([0,255,0,255])*4)*8
                if call(12,struct.pack("<QQI",readback,0,256))!=placed_expected:
                    raise RuntimeError("placed input/base-instance pixel mismatch")
                # Indirect execution uses real GPU-copied records and a
                # live count through production opcode 128. Verify pixels,
                # signed base vertex, stride, count clamp and zero commands.
                ia=handle(10,struct.pack("<Q",128))
                ic=handle(10,struct.pack("<Q",4))
                iu=handle(10,struct.pack("<Q",128))
                prefix=bytes(16)+struct.pack("<6f4iI",0.,0.,8.,8.,0.,1.,0,0,8,8,0)
                indexed_template=struct.pack("<QQ3Ii4I3Q",image,pipeline,1,1,0,0,2,0,57,0,pi,0,16)+placed_rows
                direct_template=struct.pack("<QQ3Ii4I3Q",image,pipeline,1,1,0,0,2,0,0,0,0,0,0)+placed_rows
                def upload_indirect(data,count):
                    call(11,struct.pack("<QQ",iu,0)+data)
                    call(11,struct.pack("<QQI",iu,120,count))
                    call(16,struct.pack("<5Q",iu,0,ia,4,len(data))+struct.pack("<5Q",iu,120,ic,0,4))
                def indirect(body,max_count,stride,expected=0,count=ic):
                    call(128,struct.pack("<4Q2I",ia,4,count,0,max_count,stride)+prefix+body,expected)
                def read_pixels():
                    call(21,struct.pack("<6Q",2,image,readback,0,32,0))
                    return call(12,struct.pack("<QQI",readback,0,256))
                def clear_indirect():
                    call(21,struct.pack("<6Q",1,image,0,0,one,one))
                clear_indirect()
                data=struct.pack("<3Ii2I",6,1,1,-1,1,0xdeadbeef)+struct.pack("<5I",0,1,0,0,0)
                upload_indirect(data,99)
                indirect(indexed_template,2,24)
                if read_pixels()!=placed_expected:
                    raise RuntimeError("indirect indexed draw pixel mismatch")
                clear_indirect()
                invalid=struct.pack("<3Ii2I",6,1,1,-1,1,0)+struct.pack("<5I",2,1,0xffffffff,0,0)
                upload_indirect(invalid,2)
                indirect(indexed_template,2,24,expected=-1)
                if read_pixels()!=bytes([0,0,255,255])*64:
                    raise RuntimeError("numeric rejection executed an indirect prefix")
                upload_indirect(data,0)
                indirect(indexed_template,2,24)
                if read_pixels()!=bytes([0,0,255,255])*64:
                    raise RuntimeError("zero indirect count changed target")
                # Compare non-indexed indirect pixels against the normal
                # dynamic raster path, using exactly the same bound views.
                direct_body=bytearray(direct_template)
                struct.pack_into("<IIIi",direct_body,16,3,1,0,0)
                call(110,prefix+direct_body)
                direct_pixels=read_pixels()
                if direct_pixels==bytes([0,0,255,255])*64:
                    raise RuntimeError("nonindexed reference drew no pixels")
                clear_indirect()
                upload_indirect(struct.pack("<4I",3,1,0,0),1)
                indirect(direct_template,1,16,count=0)
                if read_pixels()!=direct_pixels:
                    raise RuntimeError("indirect nonindexed draw pixel mismatch")
                for ident in (ia,ic,iu):call(15,struct.pack("<Q",ident))
                print("V07 INDIRECT_GRAPHICS_RPC PASS indexed=1 nonindexed=1 gpu_copy=1 count_clamp=1 zero=1 invalid_numeric=1",flush=True)
                # Depth/stencil state is independent of the vertex layout.
                # Exercise actual persistent depth writes, stencil update,
                # read-only testing, reference changes and invalid attachments.
                z=handle(20,struct.pack("<4I",8,8,20,10))
                wrong_z=handle(20,struct.pack("<4I",4,4,20,10))
                depth_only=handle(20,struct.pack("<4I",8,8,40,10))
                state_z=struct.pack("<11I",28,20,0,15,0,0,0,0,0,0,0)
                def depth_create(words,state_bytes=state_z):
                    return state_bytes+struct.pack("<14I",*words)+struct.pack("<I",len(named))+named+shaders
                # LESS, write depth, stencil EQUAL, increment saturate on
                # pass (front/back). The stencil reference is dynamic.
                write_words=[1,1,2,1,255,255,1,1,4,3,1,1,4,3]
                test_words=[0,0,8,1,255,0,1,1,1,3,1,1,1,3]
                invalid_words=write_words.copy();invalid_words[2]=9
                call(104,depth_create(invalid_words),expected=-1)
                call(104,depth_create(write_words,struct.pack("<11I",28,40,0,15,0,0,0,0,0,0,0)),expected=-1)
                zp=handle(104,depth_create(write_words))
                sp=handle(104,depth_create(test_words))
                def zdraw(p,ref=3,attachment=z,expected=0):
                    # Nonindexed two triangles use the first three vertices
                    # only if count=3; the index view supplies the full quad.
                    body=struct.pack("<QQ3Ii4I3Q",image,p,6,1,1,-1,2,0,57,0,pi,0,16)+placed_rows
                    call(106,struct.pack("<QII",attachment,ref,0)+body,expected)
                def zclear(attachment=z,depth=1.0,stencil=3,expected=0):
                    call(105,struct.pack("<QfI",attachment,depth,stencil),expected)
                def colors(left,right):
                    call(21,struct.pack("<6Q",2,image,readback,0,32,0))
                    expected=(bytes(left)*4+bytes(right)*4)*8
                    if call(12,struct.pack("<QQI",readback,0,256))!=expected:
                        raise RuntimeError("depth/stencil pixel mismatch")
                blue=[0,0,255,255];red=[255,0,0,255];green=[0,255,0,255]
                call(21,struct.pack("<6Q",1,image,0,0,one,one))
                zdraw(zp,expected=-1)
                zclear(depth=float("nan"),expected=-1)
                zclear(depth_only,stencil=1,expected=-1)
                zclear();zclear(wrong_z)
                zclear(depth_only,stencil=0)
                zdraw(zp,attachment=wrong_z,expected=-1)
                zdraw(zp,attachment=depth_only,expected=-1)
                zdraw(zp,ref=256,expected=-1)
                colors(blue,blue)
                zdraw(zp);colors(red,blue)
                # Change the existing geometry's color but not its position.
                green_vb=bytes(12)+b"".join(struct.pack("<ff4B",x,y,0,255,0,255)
                        for x,y in [(-1,-1),(0,-1),(-1,1),(0,1)])
                call(11,struct.pack("<QQ",vertices,0)+green_vb)
                call(16,struct.pack("<5Q",vertices,0,pv,0,60))
                zdraw(zp,ref=4);colors(red,blue)  # equal depth, rejects
                zdraw(sp,ref=3);colors(red,blue)  # old stencil, rejects
                zdraw(sp,ref=4);colors(green,blue) # incremented stencil
                for ident in (zp,sp):
                    call(24,struct.pack("<Q",ident))
                for ident in (z,wrong_z,depth_only):
                    call(22,struct.pack("<Q",ident))
                call(11,struct.pack("<QQ",vertices,0)+vb)
                call(16,struct.pack("<5Q",vertices,0,pv,0,60))
                print("P1 DEPTH_STENCIL_RPC PASS draws=4 pixel_checks=5 negatives=8",flush=True)
                # The translated fragment program writes independent float
                # and integer outputs. Check both images, including exact
                # write masks and target-order validation.
                if mrt_ps is None:
                    raise RuntimeError("missing MRT fragment module")
                mrt_blobs=[root.read_bytes(),vs.read_bytes(),mrt_ps.read_bytes()]
                mrt_shaders=struct.pack("<3I",*(len(b) for b in mrt_blobs))+b"".join(mrt_blobs)
                mrt_state=struct.pack("<11I",28,0,0,9,0,0,0,0,0,0,0)
                mrt_extra=struct.pack("<9I",42,1,0,0,0,0,0,0,0)
                def mrt_create(extra=mrt_extra):
                    return struct.pack("<I",2)+mrt_state+bytes(56)+struct.pack("<I",len(named))+extra+named+mrt_shaders
                call(107,mrt_create(struct.pack("<9I",42,1,1,2,1,1,2,1,1)),expected=-1)
                mp=handle(107,mrt_create())
                aux=handle(20,struct.pack("<3I",8,8,42))
                small=handle(20,struct.pack("<3I",4,4,42))
                wrong=handle(20,struct.pack("<3I",8,8,28))
                call(21,struct.pack("<6Q",1,image,0,0,one,one))
                call(21,struct.pack("<6Q",1,aux,0,0,0,0))
                body=struct.pack("<QQ3Ii4I3Q",image,mp,6,2,1,-1,2,0,57,0,pi,0,16)+placed_rows
                def mdraw(target,expected=0):
                    call(108,struct.pack("<QIIQ",0,0,1,target)+body,expected)
                mdraw(image,expected=-1)
                mdraw(small,expected=-1)
                mdraw(wrong,expected=-1)
                call(101,body,expected=-1)
                colors(blue,blue)
                call(21,struct.pack("<6Q",2,aux,readback,0,32,0))
                if call(12,struct.pack("<QQI",readback,0,256))!=bytes(256):
                    raise RuntimeError("rejected MRT draw changed auxiliary target")
                mdraw(aux)
                colors([255,0,255,255],blue)
                call(21,struct.pack("<6Q",2,aux,readback,0,32,0))
                if call(12,struct.pack("<QQI",readback,0,256))!=struct.pack("<I",37)*64:
                    raise RuntimeError("MRT integer output mismatch")
                call(24,struct.pack("<Q",mp))
                for ident in (aux,small,wrong):
                    call(22,struct.pack("<Q",ident))
                print("P1 MRT_RPC PASS draws=1 targets=2 pixels=128 negatives=5",flush=True)
                # Full normalized profile (opcode 112) and ordered attachment
                # draw, using the five-target title shape and the eight-target
                # architectural maximum. Every auxiliary location writes a
                # distinct value; reject aliasing before touching any image.
                if wide_mrt is None or set(wide_mrt)!={5,8}:
                    raise RuntimeError("missing wide MRT modules")
                for count,module in sorted(wide_mrt.items()):
                    blobs=[root.read_bytes(),vs.read_bytes(),module.read_bytes()]
                    wire=struct.pack("<3I",*map(len,blobs))+b"".join(blobs)
                    profile=struct.pack("<9I",1,0xffffffff,0,3,1,1,0,0,0)
                    extra=struct.pack("<9I",42,1,0,0,0,0,0,0,0)*(count-1)
                    body=profile+struct.pack("<I",count)+mrt_state+bytes(56)+struct.pack("<I",len(named))+extra+named+wire
                    bad=bytearray(body);struct.pack_into("<I",bad,36,9)
                    call(112,bad,expected=-1)
                    wide=handle(112,body)
                    targets=[handle(20,struct.pack("<3I",8,8,42)) for _ in range(count-1)]
                    call(21,struct.pack("<6Q",1,image,0,0,one,one))
                    for target in targets:call(21,struct.pack("<6Q",1,target,0,0,0,0))
                    draw=struct.pack("<QQ3Ii4I3Q",image,wide,6,2,1,-1,2,0,57,0,pi,0,16)+placed_rows
                    def wide_draw(rows,expected=0):
                        prefix=struct.pack("<QII",0,0,len(rows))+b"".join(struct.pack("<Q",t) for t in rows)
                        call(108,prefix+draw,expected)
                    wide_draw(targets[:-1],expected=-1)
                    wide_draw([targets[0]]*len(targets),expected=-1)
                    colors(blue,blue)
                    for target in targets:
                        call(21,struct.pack("<6Q",2,target,readback,0,32,0))
                        if call(12,struct.pack("<QQI",readback,0,256))!=bytes(256):
                            raise RuntimeError("rejected wide MRT draw changed a target")
                    wide_draw(targets)
                    colors([255,0,255,255],blue)
                    for location,target in enumerate(targets,1):
                        call(21,struct.pack("<6Q",2,target,readback,0,32,0))
                        if call(12,struct.pack("<QQI",readback,0,256))!=struct.pack("<I",100+location)*64:
                            raise RuntimeError("wide MRT location/readback mismatch")
                    call(24,struct.pack("<Q",wide))
                    for target in targets:call(22,struct.pack("<Q",target))
                    print(f"V07 WIDE_MRT_RPC PASS targets={count} draws=1 pixels={count*64} negatives=3",flush=True)
                print("V07 WIDE_MRT_MATRIX PASS draws=2 targets=13 pixels=832 negatives=6",flush=True)
                # Full quad occupies the left half in clip space. Shift
                # viewport, clip by signed scissor, and verify exact rectangle.
                call(21,struct.pack("<6Q",1,image,0,0,one,one))
                dynamic_body=struct.pack("<QQ3Ii4I3Q",image,pipeline,6,1,1,-1,2,0,57,0,pi,0,16)+placed_rows
                def dynamic_draw(vp,scissor,expected=0):
                    call(109,bytes(16)+struct.pack("<6f4i",*vp,*scissor)+dynamic_body,expected)
                good=(2.,2.,4.,4.,0.25,0.75)
                for vp,sc in [((2.,2.,0.,4.,0.,1.),(0,0,8,8)),
                              ((float("nan"),2.,4.,4.,0.,1.),(0,0,8,8)),
                              ((2.,2.,4.,4.,0.8,0.2),(0,0,8,8)),
                              (good,(5,0,1,8))]:
                    dynamic_draw(vp,sc,expected=-1)
                colors(blue,blue)
                dynamic_draw(good,(3,-10,100,5))
                call(21,struct.pack("<6Q",2,image,readback,0,32,0))
                expect=b"".join(bytes(red if x==3 and 2<=y<5 else blue) for y in range(8) for x in range(8))
                if call(12,struct.pack("<QQI",readback,0,256))!=expect:
                    raise RuntimeError("dynamic viewport/scissor pixel mismatch")
                dynamic_draw(good,(9,9,10,10))
                call(21,struct.pack("<6Q",2,image,readback,0,32,0))
                if call(12,struct.pack("<QQI",readback,0,256))!=expect:
                    raise RuntimeError("empty scissor modified image")
                print("P1 DYNAMIC_DRAW PASS draws=2 pixels=128 negatives=4",flush=True)
                if table_ps is None or table_root is None:
                    raise RuntimeError("missing table fixture")
                table_blobs=[table_root.read_bytes(),vs.read_bytes(),table_ps.read_bytes()]
                table_shaders=struct.pack("<3I",*(len(b) for b in table_blobs))+b"".join(table_blobs)
                tp=handle(102,state+struct.pack("<I",len(named))+named+table_shaders)
                plan=call(111,struct.pack("<Q",tp))
                words=struct.unpack("<513I",plan)
                if words[:9]!=(2,0,7,2,32,0,9,0,32) or any(words[9:]):
                    raise RuntimeError("guest graphics table plan mismatch")
                # Two RGBA8 images, one initialized sampled source and
                # another uninitialized candidate. Source is distinct from RT.
                tex=handle(20,struct.pack("<4I",8,8,28,1))
                uninit=handle(20,struct.pack("<4I",8,8,28,1))
                call(21,struct.pack("<6Q",1,tex,one,0,one,one))
                uniform=handle(10,struct.pack("<Q",256))
                call(11,struct.pack("<QQ",uniform,0)+struct.pack("<4f",0.0,1.0,1.0,1.0))
                table_body=struct.pack("<QQ3Ii4I3Q",image,tp,6,2,1,-1,2,0,57,0,pi,0,16)+placed_rows
                def table_draw(rows,expected=0):
                    prefix=bytes(16)+struct.pack("<6f4iI",0.,0.,8.,8.,0.,1.,0,0,8,8,len(rows))
                    call(110,prefix+b"".join(struct.pack("<5Q",*row) for row in rows)+table_body,expected)
                rows=[(0,7,tex,0,0),(0,9,uniform,0,16)]
                call(21,struct.pack("<6Q",1,image,0,0,one,one))
                for bad in [rows[:1],rows+[rows[0]],[(0,8,tex,0,0),rows[1]],[(0,7,image,0,0),rows[1]],
                            [(0,7,uninit,0,0),rows[1]],[rows[0],(0,9,uniform,248,16)]]:
                    table_draw(bad,expected=-1)
                colors(blue,blue)
                table_draw(rows)
                colors([0,0,255,255],[0,0,255,255])
                # Change source texel and test actual descriptor data rather
                # than merely checking the same color as the previous clear.
                call(21,struct.pack("<6Q",1,tex,one,one,0,one))
                table_draw(rows)
                colors(green,green)
                # Mixed volatile/static root ranges must keep the same logical
                # descriptor coordinates but carry volatility in RPC 111.
                # This exercises native execution, not guest deferred capture.
                volatile_root=bytearray(table_blobs[0])
                assert struct.unpack_from("<I",volatile_root,44+15*4)[0]==0
                struct.pack_into("<I",volatile_root,44+15*4,1)
                vb=[bytes(volatile_root),*table_blobs[1:]]
                volatile_shaders=struct.pack("<3I",*(len(b) for b in vb))+b"".join(vb)
                vpipeline=handle(102,state+struct.pack("<I",len(named))+named+volatile_shaders)
                plan=struct.unpack("<513I",call(111,struct.pack("<Q",vpipeline)))
                if plan[:9]!=(2,0,7,0x80000002,32,0,9,0,32) or any(plan[9:]):
                    raise RuntimeError("volatile graphics table plan mismatch")
                original_body=table_body
                table_body=bytearray(table_body)
                struct.pack_into("<Q",table_body,8,vpipeline)
                table_body=bytes(table_body)
                table_draw(rows)
                colors(green,green)
                # Same pipeline and descriptor coordinates, different resource.
                call(21,struct.pack("<6Q",1,uninit,one,0,one,one))
                table_draw([(0,7,uninit,0,0),rows[1]])
                colors(blue,blue)
                table_draw(rows[:1],expected=-1)
                call(24,struct.pack("<Q",vpipeline))
                table_body=original_body
                print("V07 VOLATILE_GRAPHICS_TABLE_RPC PASS draws=2 pixels=128 missing_rejected=1",flush=True)
                # Replace the CBV table range with four inline root DWORDs.
                # Retain the volatile SRV and static sampler.
                root_words=[2,2,24,1,92,1, 0,5,48, 1,5,80,
                            1,56, 0,1,1,0,1,7, 3,0,4,
                            0,3,3,3,0,1,8,0,0,0,2,0,5]
                root_payload=struct.pack("<"+"I"*len(root_words),*root_words)
                root_bytes=struct.pack("<11I",0x43425844,0,0,0,0,1,44+len(root_payload),1,36,0x30535452,len(root_payload))+root_payload
                cb=[root_bytes,*table_blobs[1:]]
                cb_shaders=struct.pack("<3I",*(len(b) for b in cb))+b"".join(cb)
                cp=handle(102,state+struct.pack("<I",len(named))+named+cb_shaders)
                plan=struct.unpack("<513I",call(111,struct.pack("<Q",cp)))
                expect=(5,0,7,0x80000002,32,1,0,6,32,1,1,6,32,1,2,6,32,1,3,6,32)
                if plan[:len(expect)]!=expect or any(plan[len(expect):]):
                    raise RuntimeError("inline graphics root constant plan mismatch")
                original_body=table_body
                table_body=bytearray(table_body)
                struct.pack_into("<Q",table_body,8,cp)
                table_body=bytes(table_body)
                constants=[(1,i,v,0,0) for i,v in enumerate((0,one,one,one))]
                cr=[(0,7,tex,0,0)]+constants
                table_draw(cr)
                colors(green,green)
                table_draw([(0,7,uninit,0,0)]+constants)
                colors(blue,blue)
                table_draw(cr[:-1],expected=-1)
                table_draw(cr+[cr[-1]],expected=-1)
                table_draw(cr[:-1]+[(1,3,1<<32,0,0)],expected=-1)
                table_draw(cr[:-1]+[(1,3,one,1,0)],expected=-1)
                call(24,struct.pack("<Q",cp))
                table_body=original_body
                print("V07 GRAPHICS_ROOT_CONSTANT_RPC PASS draws=2 pixels=128 negatives=4",flush=True)
                call(22,struct.pack("<Q",tex))
                table_draw(rows,expected=-1)
                call(24,struct.pack("<Q",tp))
                call(22,struct.pack("<Q",uninit))
                call(15,struct.pack("<Q",uniform))
                print("P1 GRAPHICS_TABLE PASS draws=2 pixels=128 negatives=7",flush=True)
                sampler_blobs=[sampler_root.read_bytes(),vs.read_bytes(),sampler_ps.read_bytes()]
                sampler_shaders=struct.pack("<3I",*(len(b) for b in sampler_blobs))+b"".join(sampler_blobs)
                sp=handle(102,state+struct.pack("<I",len(named))+named+sampler_shaders)
                plan=struct.unpack("<513I",call(111,struct.pack("<Q",sp)))
                if plan[:9]!=(2,0,7,2,32,1,4,3,32) or any(plan[9:]):
                    raise RuntimeError("dynamic sampler plan mismatch")
                tex=handle(20,struct.pack("<4I",2,1,28,1))
                staging=handle(10,struct.pack("<Q",8))
                call(11,struct.pack("<QQ",staging,0)+bytes([255,0,0,255,0,255,0,255]))
                call(21,struct.pack("<6Q",4,tex,staging,0,8,0))
                sample_body=struct.pack("<QQ3Ii4I3Q",image,sp,6,2,1,-1,2,0,57,0,pi,0,16)+placed_rows
                def sample_draw(mode,bias=0,lods=0,reserved=0,expected=0):
                    rows=[(0,7,tex,0,0),(1,4,mode|(bias<<32),lods,reserved)]
                    prefix=bytes(16)+struct.pack("<6f4iI",0.,0.,8.,8.,0.,1.,0,0,8,8,2)
                    call(110,prefix+b"".join(struct.pack("<5Q",*row) for row in rows)+sample_body,expected)
                clamp=0x03030300
                wrap=0x03030100
                call(21,struct.pack("<6Q",1,image,0,0,one,one))
                sample_draw(0,expected=-1)
                sample_draw(clamp|128,expected=-1)
                sample_draw(clamp,bias=0x7fc00000,expected=-1)
                sample_draw(clamp,reserved=1,expected=-1)
                colors(blue,blue)
                sample_draw(wrap)
                colors(red,red)
                sample_draw(clamp)
                colors(green,green)
                sample_draw(clamp|0x15)
                colors(green,green)
                call(24,struct.pack("<Q",sp))
                call(22,struct.pack("<Q",tex))
                call(15,struct.pack("<Q",staging))
                print("P1 DYNAMIC_SAMPLER PASS draws=3 pixels=192 negatives=4",flush=True)
                # Two fixed texture and CBV array elements at distinct heap slots.
                array_blobs=[array_root.read_bytes(),vs.read_bytes(),array_ps.read_bytes()]
                array_shaders=struct.pack("<3I",*(len(b) for b in array_blobs))+b"".join(array_blobs)
                ap=handle(102,state+struct.pack("<I",len(named))+named+array_shaders)
                plan=struct.unpack("<513I",call(111,struct.pack("<Q",ap)))
                if plan[:17]!=(4,0,7,2,32,0,8,2,32,0,9,0,32,0,10,0,32) or any(plan[17:]):
                    raise RuntimeError("fixed descriptor array plan mismatch")
                t0=handle(20,struct.pack("<4I",8,8,28,1))
                t1=handle(20,struct.pack("<4I",8,8,28,1))
                call(21,struct.pack("<6Q",1,t0,one,0,0,one))
                call(21,struct.pack("<6Q",1,t1,0,one,0,one))
                c0=handle(10,struct.pack("<Q",256))
                c1=handle(10,struct.pack("<Q",256))
                call(11,struct.pack("<QQ",c0,0)+struct.pack("<4f",1.,1.,1.,1.))
                call(11,struct.pack("<QQ",c1,0)+struct.pack("<4f",0.,0.,0.,0.))
                array_body=struct.pack("<QQ3Ii4I3Q",image,ap,6,2,1,-1,2,0,57,0,pi,0,16)+placed_rows
                def array_draw(rows,expected=0):
                    prefix=bytes(16)+struct.pack("<6f4iI",0.,0.,8.,8.,0.,1.,0,0,8,8,len(rows))
                    call(110,prefix+b"".join(struct.pack("<5Q",*row) for row in rows)+array_body,expected)
                rows=[(0,7,t0,0,0),(0,8,t1,0,0),(0,9,c0,0,16),(0,10,c1,0,16)]
                for bad in [rows[:-1],rows+[rows[0]],[(0,7,t0,0,0),(0,11,t1,0,0),*rows[2:]]]:
                    array_draw(bad,expected=-1)
                call(21,struct.pack("<6Q",1,image,0,0,one,one))
                colors(blue,blue)
                array_draw(rows)
                colors(red,red)
                array_draw([*rows[:2],(0,9,c1,0,16),(0,10,c0,0,16)])
                colors(green,green)
                array_draw([(0,7,t1,0,0),(0,8,t0,0,0),*rows[2:]])
                colors(green,green)
                call(24,struct.pack("<Q",ap))
                # Dynamic, GPU-read descriptor index (not a compile-time literal).
                indexed_blobs=[array_root.read_bytes(),vs.read_bytes(),indexed_ps.read_bytes()]
                indexed_shaders=struct.pack("<3I",*(len(b) for b in indexed_blobs))+b"".join(indexed_blobs)
                ip=handle(102,state+struct.pack("<I",len(named))+named+indexed_shaders)
                plan=struct.unpack("<513I",call(111,struct.pack("<Q",ip)))
                if plan[:9]!=(2,0,9,0,32,0,10,0,32) or any(plan[9:]):
                    raise RuntimeError("dynamic CBV array plan mismatch")
                array_body=struct.pack("<QQ3Ii4I3Q",image,ip,6,2,1,-1,2,0,57,0,pi,0,16)+placed_rows
                call(11,struct.pack("<QQ",c0,0)+struct.pack("<4f",0.,0.,1.,1.))
                call(11,struct.pack("<QQ",c1,0)+struct.pack("<4f",0.,1.,0.,1.))
                array_draw(rows[2:])
                colors(blue,blue)
                call(11,struct.pack("<QQ",c0,0)+struct.pack("<4f",1.,0.,0.,1.))
                array_draw(rows[2:])
                colors(green,green)
                array_draw(rows[2:3],expected=-1)
                call(24,struct.pack("<Q",ip))
                print("P1 DYNAMIC_DESCRIPTOR_INDEX PASS draws=2 pixels=128 negatives=1",flush=True)
                # Read enabled features from this authenticated session's
                # own host log. Unsupported indexing must fail before driver
                # pipeline creation; supported indexing must actually render.
                feature_lines=[l for l in log.read_text(errors="replace").splitlines()
                               if l.startswith("V07 GRAPHICS_DESCRIPTOR_INDEXING ")]
                if not feature_lines:
                    raise RuntimeError("missing indexing feature negotiation receipt")
                features=dict(pair.split("=",1) for pair in feature_lines[-1].split()[2:])
                cases=[
                    ("nonuniform_uniform",nonuniform_ps,rows[2:],(2,0,9,0,32,0,10,0,32)),
                    ("nonuniform_sampled",nonuniform_texture_ps,rows[:2],(2,0,7,2,32,0,8,2,32)),
                ]
                for feature,module,selected,expected_plan in cases:
                    parts=[array_root.read_bytes(),vs.read_bytes(),module.read_bytes()]
                    shader_wire=struct.pack("<3I",*(len(b) for b in parts))+b"".join(parts)
                    create_wire=state+struct.pack("<I",len(named))+named+shader_wire
                    if features.get(feature)=="false":
                        call(102,create_wire,expected=-1)
                        nonuniform_unsupported+=1
                        print(f"P1 NONUNIFORM_INDEX UNSUPPORTED feature={feature} rejected=1",flush=True)
                        continue
                    if features.get(feature)!="true":
                        raise RuntimeError(f"missing negotiated feature {feature}")
                    np=handle(102,create_wire)
                    plan=struct.unpack("<513I",call(111,struct.pack("<Q",np)))
                    if plan[:9]!=expected_plan or any(plan[9:]):
                        raise RuntimeError(f"nonuniform descriptor plan mismatch {feature}")
                    array_body=struct.pack("<QQ3Ii4I3Q",image,np,6,2,1,-1,2,0,57,0,pi,0,16)+placed_rows
                    array_draw(selected)
                    colors(red,green)
                    swapped=[(selected[0][0],selected[0][1],*selected[1][2:]),
                             (selected[1][0],selected[1][1],*selected[0][2:])]
                    array_draw(swapped)
                    colors(green,red)
                    nonuniform_draws+=2
                    call(24,struct.pack("<Q",np))
                    print(f"P1 NONUNIFORM_INDEX PASS feature={feature} draws=2 pixels=128",flush=True)
                for t in (t0,t1): call(22,struct.pack("<Q",t))
                for c in (c0,c1): call(15,struct.pack("<Q",c))
                print("P1 FIXED_DESCRIPTOR_ARRAY PASS draws=3 pixels=192 negatives=3",flush=True)
                # A shader writes every pixel's index to a bounded storage
                # buffer region; surrounding bytes must remain untouched.
                uav_blobs=[uav_root.read_bytes(),vs.read_bytes(),uav_ps.read_bytes()]
                uav_shaders=struct.pack("<3I",*(len(b) for b in uav_blobs))+b"".join(uav_blobs)
                up=handle(102,state+struct.pack("<I",len(named))+named+uav_shaders)
                plan=struct.unpack("<513I",call(111,struct.pack("<Q",up)))
                if plan[:5]!=(1,0,6,4,32) or any(plan[5:]):
                    raise RuntimeError("graphics UAV plan mismatch")
                dest=handle(10,struct.pack("<Q",768))
                sentinel=bytes([0xa5])*768
                call(11,struct.pack("<QQ",dest,0)+sentinel)
                array_body=struct.pack("<QQ3Ii4I3Q",image,up,6,2,1,-1,2,0,57,0,pi,0,16)+placed_rows
                for bad in [[],[(0,6,dest,512,512)],[(0,6,dest,1,256)],[(0,6,pv,0,60)],[(0,6,pi,0,16)]]:
                    array_draw(bad,expected=-1)
                if call(12,struct.pack("<QQI",dest,0,768))!=sentinel:
                    raise RuntimeError("rejected UAV draw modified destination")
                array_draw([(0,6,dest,256,256)])
                colors(green,green)
                expected=sentinel[:256]+struct.pack("<64I",*(0x12340000+i for i in range(64)))+sentinel[512:]
                if call(12,struct.pack("<QQI",dest,0,768))!=expected:
                    raise RuntimeError("graphics UAV write or bounds mismatch")
                call(24,struct.pack("<Q",up))
                # Same fragment program, now with an explicit root UAV.
                # Root descriptors have no supplied length: the accessible
                # native view is the complete resource suffix.
                root_uav_words=[2,1,24,0,48,1,4,5,36,1,0,0]
                root_uav_payload=struct.pack("<12I",*root_uav_words)
                root_uav=struct.pack("<11I",0x43425844,0,0,0,0,1,92,1,36,0x30535452,48)+root_uav_payload
                ub=[root_uav,*uav_blobs[1:]]
                up2=handle(102,state+struct.pack("<I",len(named))+named+struct.pack("<3I",*(len(b) for b in ub))+b"".join(ub))
                if any(struct.unpack("<513I",call(111,struct.pack("<Q",up2)))):
                    raise RuntimeError("root UAV incorrectly appeared in table plan")
                call(11,struct.pack("<QQ",dest,0)+sentinel)
                def root_uav_draw(resource,offset,expected=0):
                    body=struct.pack("<QQ3Ii4I3Q",image,up2,6,2,1,-1,2,1,57,0,pi,0,16)+placed_rows
                    body+=struct.pack("<IIQQ",0,0,resource,offset)
                    call(110,bytes(16)+struct.pack("<6f4iI",0.,0.,8.,8.,0.,1.,0,0,8,8,0)+body,expected)
                for resource,offset in [(dest,1),(dest,768),(pv,0),(pi,0)]:
                    root_uav_draw(resource,offset,expected=-1)
                if call(12,struct.pack("<QQI",dest,0,768))!=sentinel:
                    raise RuntimeError("rejected root UAV modified destination")
                root_uav_draw(dest,256)
                colors(green,green)
                if call(12,struct.pack("<QQI",dest,0,768))!=expected:
                    raise RuntimeError("root UAV write or bounds mismatch")
                call(24,struct.pack("<Q",up2))
                call(15,struct.pack("<Q",dest))
                print("V07 GRAPHICS_ROOT_UAV_RPC PASS draws=1 pixels=64 storage_words=64 negatives=4",flush=True)
                print("P1 GRAPHICS_BUFFER_UAV PASS draws=1 pixels=64 storage_words=64 negatives=5",flush=True)
                # Four actual samples per pixel. Resolve through the existing
                # native image operation, never use a single-sample substitute.
                ms=handle(74,struct.pack("<5IQ",8,8,28,9,4,0))
                def profile_create(samples=4,mask=0xffffffff,alpha=0,cull=1,ccw=1):
                    profile=struct.pack("<9I",samples,mask,alpha,3,cull,ccw,0,0,0)
                    return profile+struct.pack("<I",1)+state+bytes(56)+struct.pack("<I",len(named))+named+shaders
                call(112,profile_create(samples=3),expected=-1)
                call(112,profile_create(cull=9),expected=-1)
                call(112,profile_create(samples=1,alpha=1),expected=-1)
                all_samples=handle(112,profile_create(alpha=1))
                no_samples=handle(112,profile_create(mask=0))
                front=handle(112,profile_create(cull=2))
                back=handle(112,profile_create(cull=3))
                def msdraw(p,target=ms,expected=0):
                    body=struct.pack("<QQ3Ii4I3Q",target,p,6,2,1,-1,2,0,57,0,pi,0,16)+placed_rows
                    call(109,bytes(16)+struct.pack("<6f4i",0.,0.,8.,8.,0.,1.,0,0,8,8)+body,expected)
                def clear_ms():
                    call(21,struct.pack("<6Q",1,ms,0,0,one,one))
                def resolve_ms():
                    call(21,struct.pack("<6Q",7,image,ms,0,0,0))
                    call(21,struct.pack("<6Q",2,image,readback,0,32,0))
                    return call(12,struct.pack("<QQI",readback,0,256))
                blue_pixels=bytes(blue)*64
                expected_ms=(bytes(red)*4+bytes(green)*4)*8
                clear_ms()
                msdraw(all_samples,target=image,expected=-1)
                msdraw(pipeline,expected=-1)
                msdraw(no_samples)
                if resolve_ms()!=blue_pixels:
                    raise RuntimeError("zero sample mask modified image")
                msdraw(all_samples)
                if resolve_ms()!=expected_ms:
                    raise RuntimeError("4x multisample resolve mismatch")
                clear_ms();msdraw(front);front_pixels=resolve_ms()
                clear_ms();msdraw(back);back_pixels=resolve_ms()
                if sorted([front_pixels,back_pixels])!=sorted([blue_pixels,expected_ms]):
                    raise RuntimeError("front/back culling mismatch")
                for ident in (all_samples,no_samples,front,back):
                    call(24,struct.pack("<Q",ident))
                call(22,struct.pack("<Q",ms))
                print("P1 RASTER_MSAA PASS draws=4 pixels=256 negatives=5 samples=4",flush=True)
                if sparse_input:
                    # Only the second 64 KiB page is resident. Fetches
                    # from unbound pages must fail without modifying color.
                    sv=handle(45,struct.pack("<Q",2*65536))
                    si=handle(45,struct.pack("<Q",2*65536))
                    for ident in (sv,si):
                        call(46,struct.pack("<QQI",ident,65536,1))
                    call(16,struct.pack("<5Q",vertices,0,sv,65536,60)+
                             struct.pack("<5Q",indices,0,si,65536,16))
                    def sparse_draw(vertex_offset=65536+12,index_offset=65536):
                        return (struct.pack("<QQ3Ii4I3Q",image,pipeline,6,1,1,-1,2,0,57,1,si,index_offset,16)+
                                struct.pack("<II3Q",0,0,sv,vertex_offset,48)+
                                struct.pack("<II3Q",1,0,po,8,16))
                    call(21,struct.pack("<6Q",1,image,0,0,one,one))
                    call(101,sparse_draw(vertex_offset=12),expected=-1)
                    call(101,sparse_draw(index_offset=0),expected=-1)
                    call(101,sparse_draw())
                    call(21,struct.pack("<6Q",2,image,readback,0,32,0))
                    if call(12,struct.pack("<QQI",readback,0,256))!=placed_expected:
                        raise RuntimeError("sparse input pixel mismatch")
                    call(46,struct.pack("<QQI",si,65536,0))
                    call(101,sparse_draw(),expected=-1)
                    for ident in (sv,si):
                        call(47,struct.pack("<Q",ident))
                    print("P1 SPARSE_INPUT PASS draws=1 pixels=64 negatives=3",flush=True)
                call(28,struct.pack("<Q",pi))
                call(101,placed_draw(),expected=-1)
                for ident in (pv,po):
                    call(28,struct.pack("<Q",ident))
                call(24,struct.pack("<Q",pipeline))
                call(22,struct.pack("<Q",image))
                for ident in (vertices,instances,indices,readback):
                    call(15,struct.pack("<Q",ident))
                call(2)
            if child.wait(timeout=30)!=0:
                raise RuntimeError("native input RPC failed to close")
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
    print("P1 INPUT_RPC PASS draws=1 pixels=64 negatives=3",flush=True)
    print("P1 NAMED_INPUT_RPC PASS draws=1 pixels=64 negatives=3",flush=True)
    print("P1 INPUT_SPECIALIZATION PASS variants=2 pixels=64 negatives=5 template_released=1",flush=True)
    print("P1 PLACED_INPUT PASS draws=1 pixels=64 negatives=5 first_instance=1 base_vertex=-1 staged_indices=1",flush=True)
    return nonuniform_draws,nonuniform_unsupported

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=pathlib.Path, required=True)
    parser.add_argument("--host", type=pathlib.Path, required=True)
    parser.add_argument("--guest-input-layout", type=pathlib.Path)
    parser.add_argument("--sparse-input", action="store_true", help="require physical sparse vertex/index residency qualification")
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)
    host = str(args.host.resolve())
    receipts = []
    negatives = 0
    access_negatives = 0
    mixed_draws = 0
    wire_draws = 0
    jit_draws = 0
    jit_negatives = 0
    # A deliberately synthetic protocol peer, NOT an ISA translator.
    # The original stage bytes in this control are already valid SPIR-V.
    compiler = args.out / "synthetic-graphics-compiler.py"
    compiler.write_text("""import os, struct, sys
data = sys.stdin.buffer.read(3*1024*1024+13)
if len(data) < 12:
    raise SystemExit(2)
sizes = struct.unpack_from('<3I', data)
if not all(0 < n <= 1024*1024 for n in sizes) or sum(sizes)+12 != len(data):
    raise SystemExit(2)
r, v, p = sizes
root, vs, ps = data[12:12+r], data[12+r:12+r+v], data[12+r+v:]
if os.environ.get('WH_SYNTHETIC_JIT_WRONG_ID') == '1':
    root = b'wrong-root'
blobs = [root, vs, ps, vs, ps]
if os.environ.get('WH_SYNTHETIC_INPUT_MAP') == '1':
    # Exact synthetic fixture only: deliberately nonsequential semantic indices.
    entries=[(0,0,b'POSITION'),(1,7,b'COLOR'),(2,3,b'INSTANCEOFFSET')]
    metadata=struct.pack('<I',len(entries))+b''.join(struct.pack('<III64s',loc,index,len(name),name) for loc,index,name in entries)
    blobs.append(metadata)
    sys.stdout.buffer.write(b'WHPSO2\\0\\0'+struct.pack('<6I', *(len(b) for b in blobs))+b''.join(blobs))
else:
    sys.stdout.buffer.write(b'WHPSO1\\0\\0'+struct.pack('<5I', *(len(b) for b in blobs))+b''.join(blobs))
""")
    for space, register in [(3, 0), (1, 7), (0, 19)]:
        directory = args.out / f"s{space}-t{register}"
        directory.mkdir()
        root = root_file(directory, space, register)
        vs = compile_module(directory, "control.vert", VS.replace("set=3,binding=0", f"set={space},binding={register}"))
        ps = compile_module(directory, "control.frag", PS)
        ps2 = compile_module(directory, "alternate.frag", PS2.replace("set=3,binding=0", f"set={space},binding={register}"))
        command = [host, "--general-raster-control", str(root), str(vs), str(ps), str(ps2)]
        result = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                text=True, timeout=120)
        print(result.stdout, end="", flush=True)
        (directory / "render.log").write_text(result.stdout)
        if result.returncode:
            raise RuntimeError(f"raster child failed: {result.returncode}")
        lines = [line.strip() for line in result.stdout.splitlines()]
        expected = [
            f"V07 GENERAL_RASTER_BINDINGS set={space} binding={register}",
            "V07 GENERAL_RASTER CONTROL PASS families=2 draws=7 pixels=448",
            "V07_GENERAL_RASTER_QUALIFICATION=PASS validation_errors=0",
        ]
        for marker in expected:
            if lines.count(marker) != 1:
                raise RuntimeError(f"expected exactly one marker: {marker!r}; got {lines.count(marker)}")
        cases = [
            (0, 0, 15, False, False), (1, 0, 0, False, False),
            (2, 0, 1, False, False), (3, 0, 15, False, True),
            (4, 0, 15, True, False), (5, 0, 15, False, False),
            (6, 1, 15, False, False),
        ]
        for case, family, mask, clip, blend in cases:
            marker = (f"V07 GENERAL_RASTER_DRAW PASS case={case} family={family} "
                      f"mask={mask} clip={str(clip).lower()} blend={str(blend).lower()} pixels=64")
            if lines.count(marker) != 1:
                raise RuntimeError(f"missing or repeated draw evidence: {marker}")
        if sum(line.startswith("V07 GENERAL_RASTER_DRAW PASS ") for line in lines) != 7:
            raise RuntimeError("unexpected draw marker count")
        receipts.append(dict(space=space, register=register, draws=7, pixels=448, validation_errors=0))
        uniform_space = (space + 1) % 4
        uniform_register = 5
        mixed_root = mixed_root_file(directory, space, register, uniform_space, uniform_register)
        mixed_source = PS2.replace("set=3,binding=0", f"set={space},binding={register}").replace(
            "void main() { color = root.rgba.grba; }",
            f"layout(set={uniform_space},binding={uniform_register},std140) uniform Tint {{ vec4 rgba; }} tint;\n"
            "void main() { color = root.rgba + tint.rgba; }")
        mixed = compile_module(directory, "mixed.frag", mixed_source)
        result = subprocess.run([host, "--general-raster-control", str(mixed_root), str(vs), str(ps), str(mixed)],
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=120)
        print(result.stdout, end="", flush=True)
        (directory / "mixed-render.log").write_text(result.stdout)
        lines = [line.strip() for line in result.stdout.splitlines()]
        expected = [
            f"V07 MIXED_RASTER_SNAPSHOT bindings=2 sets={max(space,uniform_space)+1} missing_rejected=1",
            "V07 GENERAL_RASTER_DRAW PASS case=6 family=1 mask=15 clip=false blend=false pixels=64",
            "V07 GENERAL_RASTER CONTROL PASS families=2 draws=7 pixels=448",
            "V07_GENERAL_RASTER_QUALIFICATION=PASS validation_errors=0",
        ]
        if result.returncode or any(lines.count(marker)!=1 for marker in expected):
            raise RuntimeError(f"mixed raster qualification failed: {result.returncode}")
        mixed_draws += 1
        # Exact identity package for the actual persistent runtime path.
        # Synthetic SPIR-V bytes serve as opaque original shader identities.
        blobs = [mixed_root.read_bytes(), vs.read_bytes(), mixed.read_bytes(), vs.read_bytes(), mixed.read_bytes()]
        package = directory / "mixed.whpso"
        package.write_bytes(b"WHPSO1\0\0" + struct.pack("<5I", *(len(b) for b in blobs)) + b"".join(blobs))
        env = os.environ.copy()
        env.pop("WORMHOLE_NATIVE_RETAIL_PSO_LIBRARY", None)
        env["WORMHOLE_NATIVE_RETAIL_PSO"] = str(package.resolve())
        result = subprocess.run([host, "--multi-root-wire-control", str(mixed_root), str(vs), str(mixed)],
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=120, env=env)
        print(result.stdout, end="", flush=True)
        (directory / "wire-render.log").write_text(result.stdout)
        marker = "V07 MULTI_ROOT_WIRE PASS draws=1 pixels=64 negatives=6 validation_errors=0"
        ordered = "V07 MULTI_ROOT_ORDERED PASS copies=1 draws=1 pixels=64 split_rejected=1"
        if result.returncode or result.stdout.splitlines().count(marker)!=1 or result.stdout.splitlines().count(ordered)!=1:
            raise RuntimeError(f"persistent multi-root wire qualification failed: {result.returncode}")
        wire_draws += 1
        # Run the identical native draw/readback controls without a library.
        env.pop("WORMHOLE_NATIVE_RETAIL_PSO", None)
        env["WORMHOLE_NATIVE_GRAPHICS_JIT_SCRIPT"] = str(compiler.resolve())
        env.pop("WH_SYNTHETIC_JIT_WRONG_ID", None)
        command = [host, "--multi-root-wire-control", str(mixed_root), str(vs), str(mixed)]
        result = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                text=True, timeout=220, env=env)
        print(result.stdout, end="", flush=True)
        (directory / "jit-render.log").write_text(result.stdout)
        lines = result.stdout.splitlines()
        if (result.returncode or lines.count(marker)!=1 or lines.count(ordered)!=1 or
                lines.count("G07 GRAPHICS_JIT_ADMITTED family=0")!=1 or
                lines.count("G07 GRAPHICS_FAMILY_REUSE_CONTROL PASS")!=1):
            raise RuntimeError(f"runtime compiler wire qualification failed: {result.returncode}")
        jit_draws += 2
        if space == 3:
            env["WH_SYNTHETIC_JIT_WRONG_ID"] = "1"
            result = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                    text=True, timeout=220, env=env)
            (directory / "jit-wrong-identity-render.log").write_text(result.stdout)
            if (not result.returncode or "G07 GRAPHICS_JIT_REJECT runtime graphics identity mismatch" not in result.stdout
                    or "G07 GRAPHICS_JIT_ADMITTED" in result.stdout):
                raise RuntimeError("runtime compiler identity mutation not rejected")
            jit_negatives += 1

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
            negatives = 2
            # A fragment SRV cannot use a vertex-only root parameter.
            vertex_only = root_file(directory, space, register, visibility=1)
            mismatch = subprocess.run([host, "--general-raster-control", str(vertex_only), str(vs), str(ps), str(ps2)],
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=120)
            if mismatch.returncode == 0 or "retail root SRV stage visibility mismatch" not in mismatch.stdout:
                raise RuntimeError(f"stage visibility not rejected:\n{mismatch.stdout}")
            root_file(directory, space, register)
            writable = compile_module(directory, "writable.frag", PS2.replace("readonly buffer", "buffer")
                .replace("color = root.rgba.grba;", "root.rgba = vec4(1); color = root.rgba.grba;"))
            mismatch = subprocess.run([host, "--general-raster-control", str(root), str(vs), str(ps), str(writable)],
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=120)
            if mismatch.returncode == 0 or "retail root SRV missing read-only contract" not in mismatch.stdout:
                raise RuntimeError(f"writable SRV not rejected:\n{mismatch.stdout}")
            access_negatives = 2
            print("V07 GENERAL_RASTER ACCESS NEGATIVE PASS visibility=1 writable=1", flush=True)
            print("V07 GENERAL_RASTER NEGATIVE PASS stage=1 root=1", flush=True)
    empty = args.out / "descriptor-free"
    empty.mkdir()
    root = empty / "root.dxbc"
    root.write_bytes(struct.pack("<17I", 0x43425844,0,0,0,0,1,68,1,36,0x30535452,24,2,0,24,0,24,0))
    vs = compile_module(empty, "free.vert", """#version 450
void main() { const vec2 p[3]=vec2[3](vec2(-1,-1),vec2(3,-1),vec2(-1,3)); gl_Position=vec4(p[gl_VertexIndex],0,1); }
""")
    ps = compile_module(empty, "free.frag", """#version 450
layout(location=0) out vec4 color;
void main() { color=vec4(1,0,0,1); }
""")
    env = os.environ.copy()
    for name in ("WORMHOLE_NATIVE_RETAIL_PSO","WORMHOLE_NATIVE_RETAIL_PSO_LIBRARY","WH_SYNTHETIC_JIT_WRONG_ID"):
        env.pop(name,None)
    env["WORMHOLE_NATIVE_GRAPHICS_JIT_SCRIPT"]=str(compiler.resolve())
    result = subprocess.run([host,"--descriptor-free-wire-control",str(root),str(vs),str(ps)],
                            stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=220,env=env)
    print(result.stdout,end="",flush=True)
    (empty/"render.log").write_text(result.stdout)
    if result.returncode or result.stdout.splitlines().count("G07 DESCRIPTOR_FREE_WIRE PASS draws=1 pixels=64 negatives=2 validation_errors=0")!=1:
        raise RuntimeError("descriptor-free runtime graphics control failed")
    # Real interpolation and flat integer aggregate linkage through the
    # existing descriptor-free execution ABI, not a synthetic reflection-only test.
    aggregate_vs = compile_module(empty, "aggregate.vert", """#version 450
layout(location=0) out mat2 matrixValue;
layout(location=2) out vec2 arrayValue[2];
layout(location=4) flat out uvec2 ids[2];
void main() {
    const vec2 p[3]=vec2[3](vec2(-1,-1),vec2(3,-1),vec2(-1,3));
    gl_Position=vec4(p[gl_VertexIndex],0,1);
    matrixValue=mat2(1,2,3,4);
    arrayValue[0]=vec2(5,6); arrayValue[1]=vec2(7,8);
    ids[0]=uvec2(9,10); ids[1]=uvec2(11,12);
}
""")
    aggregate_ps = compile_module(empty, "aggregate.frag", """#version 450
layout(location=0) in mat2 matrixValue;
layout(location=2) in vec2 arrayValue[2];
layout(location=4) flat in uvec2 ids[2];
layout(location=0) out vec4 color;
void main() {
    bool ok=all(lessThan(abs(matrixValue[0]-vec2(1,2)),vec2(0.001))) &&
            all(lessThan(abs(matrixValue[1]-vec2(3,4)),vec2(0.001))) &&
            all(lessThan(abs(arrayValue[0]-vec2(5,6)),vec2(0.001))) &&
            all(lessThan(abs(arrayValue[1]-vec2(7,8)),vec2(0.001))) &&
            all(equal(ids[0],uvec2(9,10))) && all(equal(ids[1],uvec2(11,12)));
    color=ok?vec4(1,0,0,1):vec4(0,1,0,1);
}
""")
    result = subprocess.run([host,"--descriptor-free-wire-control",str(root),str(aggregate_vs),str(aggregate_ps)],
                            stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=220,env=env)
    print(result.stdout,end="",flush=True)
    (empty/"aggregate-render.log").write_text(result.stdout)
    if result.returncode or result.stdout.splitlines().count("G07 DESCRIPTOR_FREE_WIRE PASS draws=1 pixels=64 negatives=2 validation_errors=0")!=1:
        raise RuntimeError("aggregate stage linkage execution failed")
    print("P1 AGGREGATE_STAGE_WIRE PASS draws=1 pixels=64 negatives=2 validation_errors=0",flush=True)
    vertex_vs=compile_module(empty,"vertex-input.vert","""#version 450
layout(location=0) in vec2 position;
layout(location=1) in vec4 color;
layout(location=2) in vec2 instanceOffset;
layout(location=0) flat out vec4 value;
void main(){
    gl_Position=vec4(position+instanceOffset,0,1);
    value=gl_InstanceIndex==0?color:color.grba;
}
""")
    vertex_ps=compile_module(empty,"vertex-input.frag","""#version 450
layout(location=0) flat in vec4 value;
layout(location=0) out vec4 color;
void main(){color=value;}
""")
    result=subprocess.run([host,"--vertex-input-control",str(vertex_vs),str(vertex_ps)],
                          stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=220,env=env)
    print(result.stdout,end="",flush=True)
    (empty/"vertex-input-render.log").write_text(result.stdout)
    lines=result.stdout.splitlines()
    if result.returncode or lines.count("P1 VERTEX_INPUT_WIRE PASS draws=1 instances=2 pixels=64 negatives=3")!=1 or lines.count("P1 VERTEX_INPUT_QUALIFICATION=PASS validation_errors=0")!=1:
        raise RuntimeError("native vertex input qualification failed")
    input_root=empty/"vertex-input-root.dxbc"
    input_root.write_bytes(struct.pack("<17I",0x43425844,0,0,0,0,1,68,1,36,0x30535452,24,2,0,24,0,24,1))
    result=subprocess.run([host,"--input-runtime-control",str(input_root),str(vertex_vs),str(vertex_ps)],
                          stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=220,env=env)
    print(result.stdout,end="",flush=True)
    (empty/"input-runtime-render.log").write_text(result.stdout)
    if result.returncode or result.stdout.splitlines().count("P1 INPUT_RUNTIME PASS indexed=1 nonindexed=1 pixels=64 negatives=5 validation_errors=0")!=1:
        raise RuntimeError("persistent input runtime qualification failed")
    mrt_ps=compile_module(empty,"mrt.frag","""#version 450
layout(location=0) in vec4 value;
layout(location=0) out vec4 color;
layout(location=1) out uint objectId;
void main(){color=value;objectId=37u;}
""")
    wide_mrt={}
    for count in (5,8):
        declarations="\n".join(f"layout(location={i}) out uint target{i};" for i in range(1,count))
        stores="".join(f"target{i}={100+i}u;" for i in range(1,count))
        wide_mrt[count]=compile_module(empty,f"wide-mrt-{count}.frag",
            "#version 450\nlayout(location=0) in vec4 value;\nlayout(location=0) out vec4 color;\n"
            +declarations+"\nvoid main(){color=value;"+stores+"}\n")
    table_ps=compile_module(empty,"graphics-table.frag","""#version 450
layout(set=0,binding=1) uniform texture2D sourceTexture;
layout(set=0,binding=2) uniform sampler sourceSampler;
layout(set=0,binding=3) uniform Tint { vec4 value; } tint;
layout(location=0) in vec4 ignored;
layout(location=0) out vec4 color;
void main(){color=texture(sampler2D(sourceTexture,sourceSampler),vec2(0.5))*tint.value;}
""")
    # RTS0 v1.1: one table with an SRV at explicit offset 7 and CBV
    # at offset 9, one static point sampler. Register != table index.
    table_words=[2,1,24,1,92,1, 0,5,36, 2,44,
                 0,1,1,0,0,7, 2,1,3,0,0,9,
                 0,3,3,3,0,1,8,0,0,0,2,0,5]
    table_payload=struct.pack("<"+"I"*len(table_words),*table_words)
    table_root=empty/"graphics-table-root.dxbc"
    table_root.write_bytes(struct.pack("<11I",0x43425844,0,0,0,0,1,44+len(table_payload),1,36,0x30535452,len(table_payload))+table_payload)
    sampler_ps=compile_module(empty,"graphics-sampler.frag","""#version 450
layout(set=0,binding=1) uniform texture2D sourceTexture;
layout(set=0,binding=2) uniform sampler sourceSampler;
layout(location=0) in vec4 ignored;
layout(location=0) out vec4 color;
void main(){color=texture(sampler2D(sourceTexture,sourceSampler),vec2(1.25,0.5));}
""")
    # Two descriptor tables, distinct heap classes, explicit offsets.
    sampler_words=[2,2,24,0,112,1,0,5,48,0,5,56,1,64,1,88,
                   0,1,1,0,0,7,3,1,2,0,0,4]
    sampler_payload=struct.pack("<"+"I"*len(sampler_words),*sampler_words)
    sampler_root=empty/"graphics-sampler-root.dxbc"
    sampler_root.write_bytes(struct.pack("<11I",0x43425844,0,0,0,0,1,44+len(sampler_payload),1,36,0x30535452,len(sampler_payload))+sampler_payload)
    array_ps=compile_module(empty,"graphics-array.frag","""#version 450
layout(set=0,binding=1) uniform texture2D sourceTextures[2];
layout(set=0,binding=5) uniform sampler sourceSampler;
layout(set=0,binding=3) uniform Tint { vec4 value; } tints[2];
layout(location=0) in vec4 ignored;
layout(location=0) out vec4 color;
void main(){
    color=texture(sampler2D(sourceTextures[0],sourceSampler),vec2(0.5))*tints[0].value
         +texture(sampler2D(sourceTextures[1],sourceSampler),vec2(0.5))*tints[1].value;
}
""")
    array_words=[2,1,24,1,92,1, 0,5,36, 2,44,
                 0,2,1,0,0,7, 2,2,3,0,0,9,
                 0,3,3,3,0,1,8,0,0,0,5,0,5]
    array_payload=struct.pack("<"+"I"*len(array_words),*array_words)
    array_root=empty/"graphics-array-root.dxbc"
    array_root.write_bytes(struct.pack("<11I",0x43425844,0,0,0,0,1,44+len(array_payload),1,36,0x30535452,len(array_payload))+array_payload)
    indexed_ps=compile_module(empty,"graphics-dynamic-index.frag","""#version 450
layout(set=0,binding=3) uniform Tint { vec4 value; } tints[2];
layout(location=0) in vec4 ignored;
layout(location=0) out vec4 color;
void main(){
    int index=clamp(int(tints[0].value.x),0,1);
    color=tints[index].value;
}
""")
    nonuniform_ps=compile_module(empty,"graphics-nonuniform-cbv.frag","""#version 450
#extension GL_EXT_nonuniform_qualifier : require
layout(set=0,binding=3) uniform Tint { vec4 value; } tints[2];
layout(location=0) in vec4 ignored;
layout(location=0) out vec4 color;
void main(){
    int index=gl_FragCoord.x<4.0?0:1;
    color=tints[nonuniformEXT(index)].value;
}
""")
    nonuniform_texture_ps=compile_module(empty,"graphics-nonuniform-texture.frag","""#version 450
#extension GL_EXT_nonuniform_qualifier : require
layout(set=0,binding=1) uniform texture2D sourceTextures[2];
layout(set=0,binding=5) uniform sampler sourceSampler;
layout(location=0) in vec4 ignored;
layout(location=0) out vec4 color;
void main(){
    int index=gl_FragCoord.x<4.0?0:1;
    color=texture(sampler2D(sourceTextures[nonuniformEXT(index)],sourceSampler),vec2(0.5));
}
""")
    assert_spirv_capability(nonuniform_ps,5306)
    assert_spirv_capability(nonuniform_texture_ps,5307)
    uav_ps=compile_module(empty,"graphics-uav.frag","""#version 450
layout(set=0,binding=1,std430) buffer Output { uint data[]; } dst;
layout(location=0) in vec4 ignored;
layout(location=0) out vec4 color;
void main(){
    uint index=uint(gl_FragCoord.y)*8u+uint(gl_FragCoord.x);
    dst.data[index]=0x12340000u+index;
    color=vec4(0,1,0,1);
}
""")
    uav_words=[2,1,24,0,68,1,0,5,36,1,44,1,1,1,0,0,6]
    uav_payload=struct.pack("<"+"I"*len(uav_words),*uav_words)
    uav_root=empty/"graphics-uav-root.dxbc"
    uav_root.write_bytes(struct.pack("<11I",0x43425844,0,0,0,0,1,44+len(uav_payload),1,36,0x30535452,len(uav_payload))+uav_payload)
    nonuniform_draws,nonuniform_unsupported=qualify_input_rpc(empty,host,input_root,vertex_vs,vertex_ps,env,args.guest_input_layout,args.sparse_input,mrt_ps,table_ps,table_root,sampler_ps,sampler_root,array_ps,array_root,indexed_ps,nonuniform_ps,nonuniform_texture_ps,uav_ps,uav_root,wide_mrt)
    instanced_vs = compile_module(empty,"instanced.vert","""#version 450
layout(location=0) flat out vec4 value;
void main() {
    const vec2 p[6]=vec2[6](vec2(-1,-1),vec2(0,-1),vec2(-1,1),
                             vec2(-1,1),vec2(0,-1),vec2(0,1));
    gl_Position=vec4(p[gl_VertexIndex]+vec2(float(gl_InstanceIndex),0),0,1);
    value=gl_InstanceIndex==0?vec4(1,0,0,1):vec4(0,1,0,1);
}
""")
    instanced_ps = compile_module(empty,"instanced.frag","""#version 450
layout(location=0) flat in vec4 value;
layout(location=0) out vec4 color;
void main() { color=value; }
""")
    result=subprocess.run([host,"--instanced-wire-control",str(root),str(instanced_vs),str(instanced_ps)],
                          stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=220,env=env)
    print(result.stdout,end="",flush=True)
    (empty/"instanced-render.log").write_text(result.stdout)
    if result.returncode or result.stdout.splitlines().count("P1 INSTANCED_WIRE PASS draws=3 pixels=192 negatives=5 validation_errors=0")!=1:
        raise RuntimeError("instanced raster execution failed")
    # Native integer fragment outputs through the exact same program/PSO
    # and command wire path, with numeric-class and blend negatives.
    for kind,ty,value,signed in [("signed","ivec4",-7,1),("unsigned","uvec4",7,0)]:
        module=compile_module(empty,kind+".frag",f"""#version 450
layout(location=0) out {ty} color;
void main() {{ color={ty}({value}); }}
""")
        result=subprocess.run([host,"--integer-wire-control",str(root),str(vs),str(module),kind],
                              stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=220,env=env)
        print(result.stdout,end="",flush=True)
        (empty/(kind+"-integer-render.log")).write_text(result.stdout)
        marker=f"P1 INTEGER_RASTER_WIRE PASS signed={signed} draws=2 pixels=128 negatives=6 validation_errors=0"
        if result.returncode or result.stdout.splitlines().count(marker)!=1:
            raise RuntimeError("integer raster control failed: "+kind)
    # Cold/warm driver cache in independent processes. Real Vulkan cache
    # bytes, not a mock; each run must independently reproduce the image.
    disk = empty / "driver-cache"
    disk.mkdir()
    env["WORMHOLE_NATIVE_PIPELINE_CACHE_DIR"] = str(disk.resolve())
    for attempt in ("cold","warm"):
        result = subprocess.run([host,"--descriptor-free-wire-control",str(root),str(vs),str(ps)],
                                stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,timeout=220,env=env)
        (empty/(attempt+"-cache-render.log")).write_text(result.stdout)
        print(result.stdout,end="",flush=True)
        marker = "CORE PIPELINE_CACHE_MISS" if attempt=="cold" else "CORE PIPELINE_CACHE_HIT bytes="
        if (result.returncode or marker not in result.stdout or "CORE PIPELINE_CACHE_SAVED bytes=" not in result.stdout
                or "G07 DESCRIPTOR_FREE_WIRE PASS" not in result.stdout):
            raise RuntimeError("driver cache control failed: "+attempt)
    if len(receipts) != 3 or negatives != 2 or access_negatives != 2 or mixed_draws != 3 or wire_draws != 3:
        raise RuntimeError("incomplete matrix")
    if (jit_draws, jit_negatives) != (6, 1):
        raise RuntimeError("incomplete runtime compiler control")
    report = dict(scope="synthetic_vulkan_raster_matrix", coordinates=receipts,
                  families_per_coordinate=2, draws=sum(r["draws"] for r in receipts),
                  pixels=sum(r["pixels"] for r in receipts), negatives=negatives,
                  shared_srv_draws=len(receipts), access_negatives=access_negatives,
                  mixed_draws=mixed_draws, mixed_pixels=64*mixed_draws, mixed_missing_rejections=mixed_draws,
                  additional_control_draws=7*mixed_draws, additional_control_pixels=448*mixed_draws,
                  wire_draws=wire_draws, wire_pixels=64*wire_draws, wire_negatives=6*wire_draws,
                  ordered_draws=wire_draws, ordered_pixels=64*wire_draws, ordered_split_rejections=wire_draws,
                  jit_draws=jit_draws, jit_pixels=64*jit_draws, jit_negatives=jit_negatives,
                  jit_translation_verified=False, descriptor_free_draws=1,descriptor_free_pixels=64,descriptor_free_negatives=2,
                  aggregate_stage_draws=1,aggregate_stage_pixels=64,aggregate_stage_negatives=2,
                  vertex_input_draws=1,vertex_input_instances=2,vertex_input_pixels=64,vertex_input_negatives=3,
                  input_runtime_draws=2,input_runtime_pixels=64,input_runtime_negatives=5,
                  input_rpc_draws=1,input_rpc_pixels=64,input_rpc_negatives=3,
                  named_input_draws=1,named_input_pixels=64,named_input_negatives=3,
                  input_specializations=2,input_specialization_pixels=64,input_specialization_negatives=5,
                  placed_input_draws=1,placed_input_pixels=64,placed_input_negatives=5,
                  depth_stencil_draws=4,depth_stencil_pixel_checks=5,depth_stencil_negatives=8,
                  mrt_draws=1,mrt_targets=2,mrt_pixels=128,mrt_negatives=5,
                  wide_mrt_draws=2,wide_mrt_targets=13,wide_mrt_pixels=832,wide_mrt_negatives=6,
                  dynamic_draws=2,dynamic_pixels=128,dynamic_negatives=4,
                  graphics_table_draws=2,graphics_table_pixels=128,graphics_table_negatives=7,
                  dynamic_sampler_draws=3,dynamic_sampler_pixels=192,dynamic_sampler_negatives=4,
                  fixed_array_draws=3,fixed_array_pixels=192,fixed_array_negatives=3,
                  dynamic_index_draws=2,dynamic_index_pixels=128,dynamic_index_negatives=1,
                  nonuniform_index_draws=nonuniform_draws,nonuniform_index_pixels=64*nonuniform_draws,
                  nonuniform_index_unsupported=nonuniform_unsupported,
                  graphics_uav_draws=1,graphics_uav_pixels=64,graphics_uav_words=64,graphics_uav_negatives=5,
                  raster_msaa_draws=4,raster_msaa_pixels=256,raster_msaa_negatives=5,
                  sparse_input_draws=int(args.sparse_input),sparse_input_pixels=64*int(args.sparse_input),sparse_input_negatives=3*int(args.sparse_input),
                  instanced_draws=3,instanced_pixels=192,instanced_negatives=5,
                  validation_errors=sum(r["validation_errors"] for r in receipts))
    (args.out / "receipt.json").write_text(json.dumps(report, indent=2) + "\n")
    print("V07 GENERAL_RASTER MATRIX PASS coordinates=3 families_per_coordinate=2 draws=21 pixels=1344 negatives=2", flush=True)

if __name__ == "__main__":
    main()
