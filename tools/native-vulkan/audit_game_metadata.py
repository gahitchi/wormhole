#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Read-only, value-redacted inventory of local MicrosoftGame.config metadata.

Public GDK schema reference only. This does not validate service identity,
package installation, ownership, or a console private interface.
"""
import argparse
import json
import os
from pathlib import Path
import re
import stat
import tempfile
import unittest
from xml.parsers import expat

LIMIT = 1024 * 1024
FIELDS = ("TitleId", "MSAAppId", "Identity", "GameOsVersion",
          "AdvancedUserModel", "NoCodePCRoot")

def inspect(data):
    if not 0 < len(data) <= LIMIT:
        return {"config": "invalid_extent"}
    stack = []
    fields = {}
    root = None
    version = None
    nested = set()
    def start(name, attrs):
        nonlocal root, version
        if len(stack) >= 64:
            raise ValueError("depth limit")
        if not stack:
            root = name
            version = attrs.get("configVersion")
        if len(stack) == 1 and name in FIELDS:
            fields.setdefault(name, []).append({"text": [], "attrs": attrs})
        if len(stack) == 2 and stack[-1] in FIELDS:
            nested.add(stack[-1])
        stack.append(name)
    def end(name):
        stack.pop()
    def chars(value):
        if len(stack) == 2 and stack[-1] in fields:
            fields[stack[-1]][-1]["text"].append(value)
    def reject(*args):
        raise ValueError("DTD or entity declaration forbidden")
    parser = expat.ParserCreate()
    parser.StartElementHandler = start
    parser.EndElementHandler = end
    parser.CharacterDataHandler = chars
    parser.StartDoctypeDeclHandler = reject
    parser.EntityDeclHandler = reject
    parser.ExternalEntityRefHandler = reject
    try:
        parser.Parse(data, True)
    except (ValueError, expat.ExpatError):
        return {"config": "invalid_xml"}
    if root != "Game":
        return {"config": "unexpected_root"}
    def field(name):
        rows = fields.get(name, [])
        if not rows:
            return "absent"
        if len(rows) != 1:
            return "duplicate"
        if name in nested:
            return "nested"
        item = rows[0]
        if name == "Identity":
            return "present" if item["attrs"].get("Name") else "missing_name"
        value = "".join(item["text"]).strip()
        if name == "TitleId":
            if item["attrs"] or not re.fullmatch(r"[0-9A-Fa-f]{8}", value):
                return "invalid_format"
            if value.upper() in ("FFFFFFFF", "00000000"):
                return "sentinel_or_zero"
            return "syntax_valid_unverified"
        return "present" if value or item["attrs"] else "empty"
    return {"config": "parsed", "schema_version": version if version in ("0", "1") else "unknown",
            "fields": {name: field(name) for name in FIELDS}}

def audit(root):
    root = Path(root).resolve(strict=True)
    matches = [p for p in root.iterdir() if p.name.casefold() == "microsoftgame.config"]
    result = {"scope": "read_only_local_metadata_inventory",
              "service_identity_verified": False, "entitlement_verified": False,
              "title_execution_verified": False}
    if not matches:
        return result | {"config": "absent"}
    if len(matches) != 1:
        return result | {"config": "ambiguous_filename"}
    path = matches[0]
    # Linux local audit: reject aliases and non-regular files, cap reads.
    try:
        fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    except OSError:
        return result | {"config": "unreadable_or_alias"}
    with os.fdopen(fd, "rb") as stream:
        st = os.fstat(stream.fileno())
        if not stat.S_ISREG(st.st_mode):
            return result | {"config": "not_regular"}
        data = stream.read(LIMIT + 1)
        after = os.fstat(stream.fileno())
        if (st.st_size, st.st_mtime_ns, st.st_ctime_ns) != (after.st_size, after.st_mtime_ns, after.st_ctime_ns):
            return result | {"config": "changed_during_read"}
    return result | inspect(data)

class Tests(unittest.TestCase):
    def test_title_states(self):
        for value, expected in (("", "invalid_format"), ("FFFFFFFF", "sentinel_or_zero"),
                                ("00000000", "sentinel_or_zero"), ("1234567", "invalid_format"),
                                ("1234abcd", "syntax_valid_unverified")):
            data = f'<Game configVersion="1"><TitleId>{value}</TitleId></Game>'.encode()
            self.assertEqual(inspect(data)["fields"]["TitleId"], expected)
            self.assertNotIn("1234abcd", json.dumps(inspect(data)))
    def test_missing_duplicate_nested(self):
        self.assertEqual(inspect(b"<Game/>")["fields"]["TitleId"], "absent")
        self.assertEqual(inspect(b"<Game><TitleId/><TitleId/></Game>")["fields"]["TitleId"], "duplicate")
        self.assertEqual(inspect(b"<Game><TitleId><X/></TitleId></Game>")["fields"]["TitleId"], "nested")
    def test_invalid_inputs(self):
        self.assertEqual(inspect(b"<!DOCTYPE Game [<!ENTITY x 'value'>]><Game>&x;</Game>")["config"], "invalid_xml")
        self.assertEqual(inspect(b"<Other/>")["config"], "unexpected_root")
        self.assertEqual(inspect(b"<Game>")["config"], "invalid_xml")
        self.assertEqual(inspect(b"x" * (LIMIT+1))["config"], "invalid_extent")
    def test_read_only(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self.assertEqual(audit(root)["config"], "absent")
            path = root / "MicrosoftGame.Config"
            path.write_bytes(b"<Game><TitleId>1234abcd</TitleId></Game>")
            before = path.read_bytes()
            r = audit(root)
            self.assertEqual(r["fields"]["TitleId"], "syntax_valid_unverified")
            self.assertFalse(r["service_identity_verified"])
            self.assertEqual(path.read_bytes(), before)
            (root / "microsoftgame.config").touch()
            self.assertEqual(audit(root)["config"], "ambiguous_filename")
            (root / "microsoftgame.config").unlink()
            path.unlink()
            path.symlink_to(root / "absent")
            self.assertEqual(audit(root)["config"], "unreadable_or_alias")

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--root", type=Path)
    mode.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        suite = unittest.defaultTestLoader.loadTestsFromTestCase(Tests)
        raise SystemExit(0 if unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful() else 1)
    print(json.dumps(audit(args.root), indent=2))

if __name__ == "__main__":
    main()
