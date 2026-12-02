#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Stage a diagnostics-only extension to the exact shared-port candidate."""
import argparse
import json
from pathlib import Path
import sys

import prepare
from qualify_wine import prepare_shared, SHARED_QUEUE

LIB = "runtime/xgameruntime/src/lib.rs"
QUEUE = "runtime/xgameruntime/src/queue.rs"
OLD = b'unsafe extern "system" fn XErrorReport(_error: i32, message: *const c_char) {\n'
NEW = b'unsafe extern "system" fn XErrorReport(error: i32, message: *const c_char) {\n    report(format_args!("XErrorReport HRESULT=0x{:08x}", error as u32));\n'
TEST = b'''
#[cfg(test)]
mod wormhole_error_diagnostics_tests {
    use super::*;

    #[test]
    fn report_numeric_codes_without_changing_query_failure() {
        // Independent synthetic inputs only; no title or service identifiers.
        let unknown = GUID::from_u128(0x9b21f847_75ef_4b93_a92c_3c1f76001234);
        assert_eq!(InitializeApiImpl(0, 0), OK);
        let mut out = 1usize as *mut c_void;
        let before = unsafe { QueryApiImpl(&unknown, &unknown, &mut out) };
        assert_eq!(before, NO_INTERFACE);
        assert!(out.is_null());
        unsafe {
            XErrorReport(0x81234567u32 as i32, ptr::null());
            XErrorReport(0x81234567u32 as i32, ptr::null());
            XErrorReport(0x01234567, c"WORMHOLE synthetic error message".as_ptr());
            XErrorReport(0, ptr::null());
        }
        out = 1usize as *mut c_void;
        assert_eq!(unsafe { QueryApiImpl(&unknown, &unknown, &mut out) }, before);
        assert!(out.is_null());
        UninitializeApiImpl();
        println!("V07 ERROR DIAGNOSTICS CONTROL PASS");
    }
}
'''

def transform(data):
    if prepare.blob(data) != prepare.FINAL[LIB] or data.count(OLD) != 1:
        raise ValueError("unexpected error reporter source")
    return data.replace(OLD, NEW, 1) + TEST

def stage(out, local_source=None):
    out = Path(out).absolute()
    out.mkdir(exist_ok=False)
    source = out / "source"
    receipt = prepare.prepare(source, local_source)
    expected, _ = prepare_shared(source, receipt["wormhole_revision"], out)
    if expected[QUEUE] != SHARED_QUEUE:
        raise ValueError("unexpected shared-port identity")
    before = (source / LIB).read_bytes()
    after = transform(before)
    (source / LIB).write_bytes(after)
    expected[LIB] = prepare.blob(after)
    prepare.verify_files(source, expected)
    prepare.git(source, "diff", "--check")
    changed = prepare.git(source, "diff", "--name-only", "-z").decode().split("\0")
    if set(filter(None, changed)) != set(expected):
        raise ValueError("unexpected diagnostic source inventory")
    result = {
        "scope": "independent_error_diagnostics_source_preparation",
        "source_preparation": receipt,
        "source_blobs": expected,
        "previous_lib_blob": prepare.blob(before),
        "service_interoperability_verified": False,
        "title_execution_verified": False,
        "runtime_verified": False,
    }
    (out / "diagnostics-source.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result, indent=2))
    return result

def verify_log(path):
    if not 0 < path.stat().st_size <= 8 * 1024 * 1024:
        raise ValueError("invalid diagnostics log extent")
    log = path.read_text(errors="replace")
    for code in ("81234567", "01234567", "00000000"):
        if "TuxBox xgameruntime: XErrorReport HRESULT=0x" + code not in log:
            raise ValueError("missing numeric error diagnostic: " + code)
    if "WORMHOLE synthetic error message" not in log:
        raise ValueError("original message was not preserved")
    if "V07 ERROR DIAGNOSTICS CONTROL PASS" not in log:
        raise ValueError("independent test did not pass")
    print("V07 NUMERIC ERROR OBSERVATION PASS codes=3 original_message=preserved")

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="action", required=True)
    s = sub.add_parser("stage")
    s.add_argument("--out", type=Path, required=True)
    s.add_argument("--local-source", type=Path)
    v = sub.add_parser("verify-log")
    v.add_argument("log", type=Path)
    a = parser.parse_args()
    if a.action == "stage":
        stage(a.out, a.local_source)
    else:
        verify_log(a.log)

if __name__ == "__main__":
    main()
