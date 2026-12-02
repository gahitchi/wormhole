#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Separate OS connectivity observations from unverified GDK readiness.

Keep the qualified baseline intact. Stage the exact V07K runtime, then
correct the networking semantic boundary. No service is enabled.
"""
import argparse
import json
from pathlib import Path
import prepare
import prepare_diagnostics

SERVICES = "runtime/xgameruntime/src/services.rs"
OLD = b"    result[12] = u8::from(level != 0);\n"
NEW = b"""    // Win32 supplies aggregate connectivity hints, not GDK readiness.
    // Unknown readiness is not a successful initialization indication.
    result[12] = 0;
"""
OLD_QUERY = b"""        Ok(hint) => {
            unsafe { std::ptr::copy_nonoverlapping(hint.as_ptr(), out, hint.len()) };
            OK
        }
"""
NEW_QUERY = b"""        Ok(hint) => {
            super::report(format_args!(
                "OS connectivity observation: level={} cost={}; GDK readiness unknown",
                u32::from_le_bytes(hint[0..4].try_into().unwrap()),
                u32::from_le_bytes(hint[4..8].try_into().unwrap())));
            // A successful host query is not a successful GDK query.
            super::NOT_IMPLEMENTED
        }
"""
OLD_TEST = b"""        assert_eq!(bytes, [2,0,0,0,3,0,0,0,0,0,0,0,1,1,0,1]);"""
NEW_TEST = b"""        assert_eq!(bytes, [2,0,0,0,3,0,0,0,0,0,0,0,0,1,0,1]);
        for level in [0,1,2,3,4,5,u32::MAX] {
            for cost in [0,1,2,3,u32::MAX] {
                let observed = map_network_hint(&Win32ConnectivityHint {
                    level, cost, approaching: 255, over: 1, roaming: 2,
                });
                assert_eq!(observed[12], 0);
                assert_eq!(observed[8..12], [0;4]);
                assert_eq!(observed[13..16], [1;3]);
                assert_eq!(u32::from_le_bytes(observed[0..4].try_into().unwrap()),
                           if level <= 4 { level } else { 0 });
                assert_eq!(u32::from_le_bytes(observed[4..8].try_into().unwrap()),
                           if cost <= 3 { cost } else { 0 });
            }
        }"""
OLD_STATUS = b"""        if status == OK {
            assert!(buffer[1] <= 4 && buffer[5] <= 3);
            assert_eq!(buffer[9..13], [0;4]);
            assert_eq!(buffer[13], u8::from(buffer[1] != 0));
        } else {
            assert!(status < 0);
            assert_eq!(buffer[1..17], [0;16]);
        }
"""
NEW_STATUS = b"""        assert!(status < 0);
        assert_eq!(buffer[1..17], [0;16]);
        // A null output is rejected without querying the host.
        assert_eq!(unsafe { network_hint(this, std::ptr::null_mut()) }, POINTER);
"""

def transform(data):
    if prepare.blob(data) != prepare.FINAL[SERVICES]:
        raise ValueError("unexpected network source identity")
    for old,new in ((OLD,NEW),(OLD_QUERY,NEW_QUERY),(OLD_TEST,NEW_TEST),(OLD_STATUS,NEW_STATUS)):
        if data.count(old) != 1:
            raise ValueError("unexpected network source fragment")
        data = data.replace(old,new,1)
    return data

def stage(out):
    result = prepare_diagnostics.stage(out)
    root = out.resolve()/"source"
    expected = dict(result["source_blobs"])
    source = root/SERVICES
    data = transform(source.read_bytes())
    source.write_bytes(data)
    expected[SERVICES] = prepare.blob(data)
    prepare.verify_files(root,expected)
    prepare.git(root,"diff","--check")
    report = {"scope":"independent_network_contract_source",
              "source_blobs":expected,"gdk_readiness_verified":False,
              "optional_services_enabled":False,"title_execution_verified":False}
    (out/"network-contract.json").write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps(report,indent=2))

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--out",type=Path,required=True)
    stage(p.parse_args().out)
