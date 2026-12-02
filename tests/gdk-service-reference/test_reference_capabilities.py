#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
import copy
import unittest
from reference_capabilities import derive, SDK, DLL, MODES, SCOPE

EXE="a"*64

def fixture():
    r={"scope":SCOPE,"sdk_version":SDK,"runtime_sha256":DLL,
       "wine_version":"wine-11.23","reference_executable_sha256":EXE,
       "observation_complete":True,"network_isolated":True}
    for key in ("console_abi_verified","account_or_entitlement_verified",
                "service_interoperability_verified","title_execution_verified",
                "public_user_event_delivery_verified"):
        r[key]=False
    for mode in MODES:
        r[mode]={"exact_native_load":True,"module_path_matches":True,
                 "initialization_returned":True,
                 "runtime_initialize":"0x00000000","exit_code":0}
    r["connectivity"].update(exit_code=3,title_id_query="0x80070490",
                             connectivity_query="0x8924010d")
    r["task-queue"]["task_queue_contract_marker"]=True
    r["user-capabilities"].update(user_max_query="0x00000000",
                                  user_max_available=1,user_signout_supported=0)
    r["network-events"].update(exit_code=7,network_register="0x8924010d",
        network_queue_create="0x00000000",network_event_marker=False,
        network_initial_notification=0,network_unregister_completed=0,
        network_post_unregister_quiet=0,network_invalid_callback=0)
    r["user-events"].update(user_event_queue_create="0x00000000",
        user_event_register="0x00000000",user_event_marker=True,
        user_event_unregister_completed=1,user_event_post_unregister_quiet=1,
        user_event_none_observed=1)
    return r

class ReferenceCapabilities(unittest.TestCase):
    def test_exact_scoped_result(self):
        r=derive(fixture(),EXE)
        self.assertEqual(len(r["verified_public_controls"]),4)
        self.assertEqual(r["observed_rejections"]["connectivity_query"],"0x8924010d")
        self.assertIn("console_abi",r["unverified"])
        self.assertIn("user_event_delivery",r["unverified"])
        self.assertFalse(r["title_provider_admitted"])
        self.assertFalse(r["title_execution_authorized"])

    def test_wrong_runtime_or_executable_or_environment(self):
        for key,value in (("runtime_sha256","b"*64),
                          ("reference_executable_sha256","b"*64),
                          ("wine_version","wine-9.0"),
                          ("sdk_version","unknown"),("scope","title")):
            with self.subTest(key=key):
                r=fixture()
                r[key]=value
                with self.assertRaises(ValueError): derive(r,EXE)

    def test_reject_incomplete_or_expanded_scope(self):
        for key,value in (("observation_complete",False),("network_isolated",False),
                          ("console_abi_verified",True),("title_execution_verified",True),
                          ("account_or_entitlement_verified",True),
                          ("service_interoperability_verified",True),
                          ("public_user_event_delivery_verified",True)):
            with self.subTest(key=key):
                r=fixture()
                r[key]=value
                with self.assertRaises(ValueError): derive(r,EXE)

    def test_missing_mode_and_native_identity(self):
        for mode in MODES:
            r=fixture()
            del r[mode]
            with self.assertRaises(ValueError): derive(r,EXE)
            for key in ("exact_native_load","module_path_matches","initialization_returned"):
                r=fixture()
                r[mode][key]=False
                with self.assertRaises(ValueError): derive(r,EXE)

    def test_status_changes_require_review(self):
        for mode,key in (("connectivity","title_id_query"),
                         ("connectivity","connectivity_query"),
                         ("network-events","network_register")):
            r=fixture()
            r[mode][key]="0x00000000"
            with self.assertRaises(ValueError): derive(r,EXE)

    def test_callback_cleanup_and_delivery_are_not_equivalent(self):
        for key,value in (("user_event_unregister_completed",0),
                          ("user_event_none_observed",0),
                          ("user_event_marker",False),
                          ("user_event_post_unregister_quiet",True)):
            r=fixture()
            r["user-events"][key]=value
            with self.assertRaises(ValueError): derive(r,EXE)

    def test_boolean_cannot_impersonate_numeric_evidence(self):
        r=fixture()
        r["user-capabilities"]["user_max_available"]=True
        with self.assertRaises(ValueError): derive(r,EXE)

    def test_derived_result_does_not_mutate_source(self):
        r=fixture()
        old=copy.deepcopy(r)
        derive(r,EXE)
        self.assertEqual(r,old)

if __name__=="__main__": unittest.main()
