#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Read Linux network state in the caller's namespace, without sending traffic.

This is a host-side observation, not an Xbox service, authentication
provider, or proof of internet access. No proprietary program is used.
"""
import argparse
import fcntl
import json
import socket
import struct
from pathlib import Path

SIOCGIFFLAGS=0x8913
IFF_UP=0x1
IFF_LOOPBACK=0x8
IFF_RUNNING=0x40

def interface_flags():
    result=[]
    with socket.socket(socket.AF_INET,socket.SOCK_DGRAM) as sock:
        for index,name in socket.if_nameindex():
            encoded=name.encode("utf-8",errors="surrogateescape")
            if len(encoded)>15:
                raise ValueError("interface name exceeds Linux IFNAMSIZ")
            data=fcntl.ioctl(sock.fileno(),SIOCGIFFLAGS,struct.pack("16s24x",encoded))
            flags=struct.unpack_from("H",data,16)[0]
            result.append((index,flags))
    return result

def classify(interfaces):
    """Distinguish observed link state from reachability."""
    non_loop=[flags for _,flags in interfaces if not flags & IFF_LOOPBACK]
    active=sum(bool(flags & IFF_UP and flags & IFF_RUNNING) for flags in non_loop)
    return {
        "inspection_complete":True,
        "non_loopback_interfaces":len(non_loop),
        "active_non_loopback_interfaces":active,
        "link_state":"no_active_non_loopback" if not active else "active_link_present",
        "internet_reachability":"unknown",
        "authenticated_user_verified":False,
        "entitlements_verified":False,
    }

def snapshot():
    try:
        # A namespace ID before and after the read detects a changed
        # observation context without exposing namespace identifiers.
        before=Path("/proc/self/ns/net").stat()
        interfaces=interface_flags()
        after=Path("/proc/self/ns/net").stat()
        if (before.st_dev,before.st_ino)!=(after.st_dev,after.st_ino):
            raise OSError("network namespace changed during observation")
        return classify(interfaces)
    except (OSError,ValueError,struct.error):
        return {
            "inspection_complete":False,
            "non_loopback_interfaces":None,
            "active_non_loopback_interfaces":None,
            "link_state":"unknown",
            "internet_reachability":"unknown",
            "authenticated_user_verified":False,
            "entitlements_verified":False,
        }

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.parse_args()
    print(json.dumps(snapshot(),indent=2))

if __name__=="__main__":
    main()
