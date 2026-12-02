#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Fail-closed capability policy for the independent public PC reference.

A report is observation data, not a credential or a provider admission.
Nothing in this module enables console interfaces, identity or entitlement
operations, modifies binaries, or authorizes a title launch.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re

SDK="2610.0.9661"
DLL="7852dfd8dae0d74d82419a9740af7996725dd8cc2aee0d32ba7e145e8dcb0ac3"
MODES=("connectivity","task-queue","user-capabilities","network-events","user-events")
SCOPE="independent_public_pc_gdk_under_wine"

def require(condition,message):
    if not condition: raise ValueError(message)

def exact_int(value,expected):
    return type(value) is int and value==expected

def status(record,key):
    value=record.get(key)
    require(isinstance(value,str) and re.fullmatch(r"0x[0-9a-f]{8}",value),
            "missing or malformed HRESULT: "+key)
    return value

def verified_mode(r,mode):
    m=r.get(mode)
    require(isinstance(m,dict),"missing reference mode: "+mode)
    require(m.get("exact_native_load") is True and m.get("module_path_matches") is True
            and m.get("initialization_returned") is True
            and status(m,"runtime_initialize")=="0x00000000",
            "runtime initialization not established: "+mode)
    require(type(m.get("exit_code")) is int,"missing process result")
    return m

def derive(r,expected_exe):
    require(isinstance(r,dict),"invalid observation")
    require(r.get("scope")==SCOPE and r.get("sdk_version")==SDK
            and r.get("runtime_sha256")==DLL and r.get("wine_version")=="wine-11.23",
            "unreviewed environment or vendor identity")
    require(re.fullmatch(r"[a-f0-9]{64}",expected_exe) is not None
            and r.get("reference_executable_sha256")==expected_exe,
            "reference executable identity mismatch")
    require(r.get("observation_complete") is True and r.get("network_isolated") is True,
            "incomplete or non-isolated observation")
    for key in ("console_abi_verified","account_or_entitlement_verified",
                "service_interoperability_verified","title_execution_verified",
                "public_user_event_delivery_verified"):
        require(r.get(key) is False,"unexpected scope claim: "+key)
    c,q,u,n,e=(verified_mode(r,mode) for mode in MODES)
    require(q["exit_code"]==0 and q.get("task_queue_contract_marker") is True,
            "task queue control not established")
    require(u["exit_code"]==0 and status(u,"user_max_query")=="0x00000000"
            and exact_int(u.get("user_max_available"),1)
            and exact_int(u.get("user_signout_supported"),0),
            "unreviewed user capability result")
    require(e["exit_code"]==0 and status(e,"user_event_queue_create")=="0x00000000"
            and status(e,"user_event_register")=="0x00000000"
            and e.get("user_event_marker") is True
            and all(exact_int(e.get(k),1) for k in ("user_event_unregister_completed",
                "user_event_post_unregister_quiet","user_event_none_observed")),
            "user event lifecycle not established")
    title=status(c,"title_id_query")
    network=status(c,"connectivity_query")
    registration=status(n,"network_register")
    require(title=="0x80070490" and network==registration=="0x8924010d"
            and c["exit_code"]==3 and n["exit_code"]==7
            and status(n,"network_queue_create")=="0x00000000"
            and n.get("network_event_marker") is False
            and all(exact_int(n.get(k),0) for k in ("network_initial_notification",
                "network_unregister_completed","network_post_unregister_quiet","network_invalid_callback")),
            "network or metadata result differs from reviewed baseline")
    return {"schema":1,"scope":"independent_public_pc_reference_capabilities",
            "runtime_sha256":DLL,"reference_executable_sha256":expected_exe,
            "wine_version":"wine-11.23",
            "verified_public_controls":["runtime_lifecycle","task_queue",
                "user_capability_query","user_event_registration_lifecycle"],
            "observed_rejections":{"title_id_query":title,"connectivity_query":network,
                "network_event_registration":registration},
            "unverified":["network_readiness","user_event_delivery","authenticated_services",
                "account_and_entitlement","console_abi","title_execution"],
            "title_provider_admitted":False,"title_execution_authorized":False}

def read(path):
    if path.is_symlink() or not path.is_file() or not 0<path.stat().st_size<=1024*1024:
        raise ValueError("invalid receipt extent")
    return path.read_bytes()

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--observation",type=Path,required=True)
    p.add_argument("--input",type=Path,required=True)
    p.add_argument("--out",type=Path,required=True)
    a=p.parse_args()
    identity=json.loads(read(a.input))
    require(identity.get("microsoft_signature_verified") is True
            and identity.get("sdk_version")==SDK and identity.get("runtime_sha256")==DLL,
            "unreviewed input identity")
    data=read(a.observation)
    result=derive(json.loads(data),identity["executable_sha256"])
    result["observation_sha256"]=hashlib.sha256(data).hexdigest()
    with a.out.open("x",encoding="utf-8") as f:
        json.dump(result,f,indent=2,sort_keys=True)
        f.write("\n")
    print(json.dumps(result,indent=2,sort_keys=True))

if __name__=="__main__":main()
