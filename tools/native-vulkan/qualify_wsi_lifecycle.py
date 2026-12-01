#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Exercise only the isolated synthetic WSI window, on a fresh Xvfb display."""
import argparse
import ctypes as C
import ctypes.util
import os
import pathlib
import re
import subprocess
import sys
import time

class ClientMessage(C.Structure):
    _fields_=[("kind",C.c_int),("serial",C.c_ulong),("send_event",C.c_int),
              ("display",C.c_void_p),("window",C.c_ulong),("message_type",C.c_ulong),
              ("format",C.c_int),("data",C.c_long*5)]
class Event(C.Union):
    _fields_=[("padding",C.c_long*24),("client",ClientMessage)]

def xlib():
    lib=C.CDLL("libX11.so.6")
    def bind(name,ret,*args):
        f=getattr(lib,name);f.restype=ret;f.argtypes=args;return f
    return (bind("XOpenDisplay",C.c_void_p,C.c_char_p),
            bind("XCloseDisplay",C.c_int,C.c_void_p),
            bind("XResizeWindow",C.c_int,C.c_void_p,C.c_ulong,C.c_uint,C.c_uint),
            bind("XSync",C.c_int,C.c_void_p,C.c_int),
            bind("XInternAtom",C.c_ulong,C.c_void_p,C.c_char_p,C.c_int),
            bind("XSendEvent",C.c_int,C.c_void_p,C.c_ulong,C.c_int,C.c_long,C.POINTER(Event)))

def main():
    p=argparse.ArgumentParser(description=__doc__)
    for name in ("host","guest","shaders","out"):
        p.add_argument("--"+name,type=pathlib.Path,required=True)
    a=p.parse_args()
    guest=a.guest.resolve();out=a.out.resolve()
    # Caller must provide a fresh isolated directory and Xvfb display.
    if out.exists() or any(guest.parent.glob("wsi-*-ready")) or any(guest.parent.glob("wsi-*-ack")):
        raise RuntimeError("fresh fixture directory and output required")
    op,close,resize,sync,atom,send=xlib()
    display=op(None)
    if not display:raise RuntimeError("isolated X display unavailable")
    env=dict(os.environ,WORMHOLE_NATIVE_PRESENT="1",WORMHOLE_NATIVE_DYNAMIC_PRESENT="1",
             WORMHOLE_NATIVE_TEST_WSI_CONTROL="1")
    script=pathlib.Path(__file__).with_name("test_pe_rpc.py")
    cmd=[sys.executable,str(script),"--host",str(a.host.resolve()),"--guest",str(guest),
         "--shaders",str(a.shaders.resolve()),"--out",str(out),"--guest-timeout","120",
         "--marker","MVP WSI DYNAMIC PASS frames=4 source_extents=3 tokens=11,12,13,14",
         "--guest-marker","MVP WSI CONTROL PASS external_resize=1 close_rejected=2"]
    proc=None
    try:
        proc=subprocess.Popen(cmd,env=env)
        def wait(name):
            deadline=time.monotonic()+70
            while not (guest.parent/name).is_file():
                if proc.poll() is not None or time.monotonic()>deadline:
                    raise RuntimeError("fixture handshake failed: "+name)
                time.sleep(.025)
        wait("wsi-resize-ready")
        host=(out/"host.log").read_text()
        ids=re.findall(r"^MVP WSI WINDOW id=(\d+)$",host,re.M)
        if len(ids)!=1:raise RuntimeError("expected exactly one native window identity")
        window=int(ids[0])
        resize(display,window,80,72);sync(display,0)
        (guest.parent/"wsi-resize-ack").touch(exist_ok=False)
        wait("wsi-close-ready")
        e=Event();e.client.kind=33;e.client.display=display;e.client.window=window
        e.client.message_type=atom(display,b"WM_PROTOCOLS",0)
        e.client.format=32;e.client.data[0]=atom(display,b"WM_DELETE_WINDOW",0)
        if not send(display,window,0,0,C.byref(e)):raise RuntimeError("WM_DELETE_WINDOW send failed")
        sync(display,0)
        (guest.parent/"wsi-close-ack").touch(exist_ok=False)
        if proc.wait(timeout=45)!=0:raise RuntimeError("WSI fixture failed")
        host=(out/"host.log").read_text()
        generations=re.findall(r"^MVP WSI GENERATION id=(\d+) extent=(\d+x\d+)$",host,re.M)
        assert generations==[("1","64x64"),("2","96x48"),("3","80x72"),("4","32x64")],generations
        assert re.findall(r"^MVP WSI WINDOW id=(\d+)$",host,re.M)==ids
        assert "MVP WSI CLOSE frame=4 generation=4" in host
        assert host.count("V06S PRESENT PASS frame=")==4
        assert "Vulkan validation ERROR" not in host
        print("MVP WSI LIFECYCLE PASS windows=1 generations=4 frames=4 external_resize=1 close=1")
    finally:
        if proc is not None and proc.poll() is None:
            # Release a waiting guest so the existing RPC runner can clean up.
            for name in ("wsi-resize-ack","wsi-close-ack"):
                (guest.parent/name).touch(exist_ok=True)
            try:proc.wait(timeout=30)
            except subprocess.TimeoutExpired:proc.terminate();proc.wait()
        close(display)
if __name__=="__main__":
    main()
