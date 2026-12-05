# SPDX-License-Identifier: GPL-3.0-only
"""Exact semantic identity and shader-package helpers for captured graphics.
No location/ordinal guessing. Public DXBC ISGN/ISG1 and SPIR-V HLSL semantic
decorations are parsed independently. Missing compiler evidence is rejected.
"""
import struct
from qualify_title_shader_corpus import chunks
from replay_title_pipelines import require

MAX=1024*1024

def unpack_package(data):
    require(data[:8] in (b"WHPSO1\0\0",b"WHPSO2\0\0"),"package magic")
    n=5 if data[:8]==b"WHPSO1\0\0" else 6
    require(len(data)>=8+4*n,"package header")
    sizes=struct.unpack_from("<"+"I"*n,data,8)
    require(all(0<x<=MAX for x in sizes) and 8+4*n+sum(sizes)==len(data),"package extent")
    at=8+4*n;parts=[]
    for size in sizes:
        parts.append(data[at:at+size]);at+=size
    return parts

def signature(original):
    parts=chunks(original)
    tags=[t for t in (b"ISGN",b"ISG1") if t in parts]
    require(len(tags)==1,"missing unique original input signature")
    raw=parts[tags[0]];require(len(raw)>=8,"input signature header")
    count,offset=struct.unpack_from("<2I",raw)
    extended=tags[0]==b"ISG1";stride=32 if extended else 24
    require(count<=32 and offset>=8 and offset%4==0 and offset+count*stride<=len(raw),"input signature extent")
    names={}
    for i in range(count):
        at=offset+stride*i
        if extended:
            stream,atname,index,system,kind,reg=struct.unpack_from("<6I",raw,at)
            require(stream==0,"unsupported input stream")
        else:
            atname,index,system,kind,reg=struct.unpack_from("<5I",raw,at)
        require(offset+count*stride<=atname<len(raw),"semantic name offset")
        end=raw.find(b"\0",atname,min(len(raw),atname+64))
        require(end>atname,"semantic string extent")
        name=raw[atname:end].decode("ascii").upper()
        if system or name.startswith("SV_"):continue
        require(name.replace("_","A").isalnum() and (name[0].isalpha() or name[0]=="_") and reg<32 and kind in (1,2,3),"semantic record")
        key=(name,index)
        require(key not in names,"duplicate original semantic")
        names[key]=reg
    return names

def stage_info(module):
    require(20<=len(module)<=MAX and len(module)%4==0,"SPIR-V extent")
    w=struct.unpack("<"+"I"*(len(module)//4),module)
    require(w[0]==0x07230203 and 0<w[3]<=1048576 and w[4]==0,"SPIR-V header")
    inputs=set();locations={};builtins=set();semantics={};push=False;entry=None;model=None
    at=5
    while at<len(w):
        n,op=w[at]>>16,w[at]&65535
        require(0<n<=len(w)-at,"SPIR-V instruction extent")
        x=w[at:at+n]
        if op==15:
            require(entry is None and n>=5 and x[3:5]==(0x6e69616d,0),"entry point")
            model=x[1];entry=set(x[5:])
        elif op==59 and n>=4:
            if x[3]==1:inputs.add(x[2])
            if x[3]==9:push=True
        elif op==71 and n==4:
            if x[2]==30:
                require(x[1] not in locations,"duplicate location");locations[x[1]]=x[3]
            if x[2]==11:builtins.add(x[1])
        elif op==5632 and n>=4 and x[2]==5635:
            data=struct.pack("<"+"I"*(n-3),*x[3:])
            end=data.find(b"\0")
            require(0<end<=63 and not any(data[end:]) and x[1] not in semantics,"semantic decoration")
            semantics[x[1]]=data[:end].decode("ascii").upper()
        elif op in (73,74,75):
            raise RuntimeError("grouped decorations unsupported")
        at+=n
    require(entry is not None and model in (0,4),"graphics stage entry")
    return dict(model=model,push=push,inputs={i:locations[i] for i in inputs&entry if i not in builtins and i in locations},
                missing_locations=len((inputs&entry)-builtins-set(locations)),semantics=semantics)

def semantic_map(original, module):
    info=stage_info(module)
    require(info["model"]==0 and not info["missing_locations"],"vertex input reflection")
    # No semantic identity is needed if the translated entry has no user
    # input locations. WHPSO2 explicitly records that zero-location fact;
    # the native package loader independently reflects the exact module.
    if not info["inputs"]:
        return struct.pack("<I",0)
    names=signature(original)
    rows=[]
    for var,loc in sorted(info["inputs"].items(),key=lambda x:x[1]):
        text=info["semantics"].get(var)
        require(text is not None,"compiler semantic decoration missing")
        keys=[(name,index) for name,index in names if text==name+str(index) or (index==0 and text==name)]
        require(len(keys)==1 and 0<=loc<32,"ambiguous or unknown original semantic")
        name,index=keys[0];b=name.encode("ascii")
        rows.append((loc,index,b))
    require(len({x[0] for x in rows})==len(rows) and len({(x[1],x[2]) for x in rows})==len(rows),"duplicate semantic map")
    return struct.pack("<I",len(rows))+b"".join(struct.pack("<3I",loc,index,len(b))+b.ljust(64,b"\0") for loc,index,b in rows)

def pack_semantic(parts,wire):
    require(len(parts)==5 and all(0<len(b)<=MAX for b in (*parts,wire)),"package extent")
    return b"WHPSO2\0\0"+struct.pack("<6I",*map(len,(*parts,wire)))+b"".join((*parts,wire))
