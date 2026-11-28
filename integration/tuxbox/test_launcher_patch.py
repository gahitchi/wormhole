# SPDX-License-Identifier: GPL-3.0-only
"""Execute selected reviewed functions with synthetic inputs and real file I/O."""
import ast
from contextlib import contextmanager, nullcontext
import hashlib
import os
from pathlib import Path
import re
import stat
from tempfile import TemporaryDirectory
from threading import Barrier, Lock, Thread
from time import monotonic, sleep
import unittest

from prepare_launcher_patch import prepare

SOURCE = Path(os.environ["WORMHOLE_UPSTREAM_SOURCE"]).read_bytes()
PATCHED = prepare(SOURCE).decode()
KEY = hashlib.sha256(b"synthetic shader").hexdigest()
STAGE = 5
NAMES = {"compile_lock", "publish_shader_pair", "cache_snapshot", "compile_request"}

class Store:
    @staticmethod
    def for_cache(_):
        return None

class Tests(unittest.TestCase):
    def setUp(self):
        self.temp = TemporaryDirectory()
        self.root = Path(self.temp.name)
        self.cache = self.root / "cache"
        self.cache.mkdir()
        self.session = self.root / "session"
        self.session.mkdir()
        self.source = self.root / (KEY + ".dxbc")
        self.source.write_bytes(b"synthetic shader")
        self.staged = []
        self.compiles = 0
        self.snapshot = None
        self.lock = Lock()
        @contextmanager
        def temporary(**kw):
            with TemporaryDirectory(**kw) as name:
                yield name
                self.staged.append(sorted(p.name for p in Path(name).iterdir()))
        def checked(path, expected):
            data = path.read_bytes()
            if hashlib.sha256(data).hexdigest() != expected:
                raise ValueError("wrong input")
            return data
        def tool(args, **kw):
            if "--hlsl-out" in args:
                self.assertEqual(Path(args[1]).read_bytes(), self.source.read_bytes())
                Path(args[args.index("--hlsl-out")+1]).write_text("synthetic")
                Path(args[args.index("--profile-out")+1]).write_text("cs_6_0")
        def compile_dxil(dxc, dxv, target, hlsl, output, *args, **kw):
            self.compiles += 1
            data = b"synthetic portable output"
            output.write_bytes(data)
            return data
        def cache_snapshot(dest, checksum, stages):
            # Real pair verification for this synthetic byte format.
            if self.snapshot is not None:
                return self.snapshot
            if dest.exists() and checksum.exists():
                data = dest.read_bytes()
                if checksum.read_text() == hashlib.sha256(data).hexdigest():
                    return data
            return None
        self.ns = dict(contextmanager=contextmanager, nullcontext=nullcontext,
            os=os, re=re, stat=stat, monotonic=monotonic, sleep=sleep,
            hashlib=hashlib, Path=Path, TemporaryDirectory=temporary,
            REQUEST_PATTERNS={".dxbc":r"[a-f0-9]{64}", ".wave32":r"[a-f0-9]{64}_w32",
                ".stencil":r"[a-f0-9]{64}_rt[0-7]", ".link":r"[a-f0-9]{64}(?:_[a-f0-9]{64}){2}"},
            verified_input=checked, container_stage=lambda *a, **k: STAGE,
            STAGE_IDS={"cs": STAGE}, exact_marker=lambda *a: False,
            DxilStore=Store, run_tool=tool, compile_dxil=compile_dxil,
            portable_pixel=lambda data: True, ToolFailure=RuntimeError)
        tree = ast.parse(PATCHED)
        tree.body = [node for node in tree.body if isinstance(node, ast.FunctionDef) and node.name in NAMES]
        # Use the actual patched functions; stub only external tool/format behavior.
        exec(compile(tree, "patched_runtime_shaders.py", "exec"), self.ns)
        self.ns["cache_snapshot"] = cache_snapshot
    def tearDown(self):
        self.temp.cleanup()
    def request(self, **kw):
        return self.ns["compile_request"](self.source, KEY, ("xshader","dxc","dxv"),
            self.cache, self.session, **kw)
    def test_warm_hit_does_not_stage_small_input(self):
        self.snapshot = b"cached"
        self.assertFalse(self.request())
        self.assertEqual(self.compiles, 0)
        self.assertNotIn("input.dxbc", self.staged[-1])
        self.assertEqual((self.session/(KEY+".cso")).read_bytes(), b"cached")
    def test_cold_then_warm_preserves_real_pair(self):
        self.assertTrue(self.request())
        self.assertIn("input.dxbc", self.staged[-1])
        self.assertFalse(self.request())
        self.assertNotIn("input.dxbc", self.staged[-1])
        self.assertEqual(self.compiles,1)
    def test_archive_still_receives_staged_input(self):
        self.snapshot = b"cached"
        seen = []
        def remember(source, inputs):
            seen.append(inputs[0].read_bytes())
        self.assertFalse(self.request(remember=remember))
        self.assertEqual(seen,[b"synthetic shader"])
        self.assertIn("input.dxbc",self.staged[-1])
    def test_large_input_stages_as_before(self):
        data = b"x"*(64*1024+1)
        key = hashlib.sha256(data).hexdigest()
        source = self.root/(key+".dxbc")
        source.write_bytes(data)
        self.snapshot = b"cached"
        self.assertFalse(self.ns["compile_request"](source,key,("xshader","dxc","dxv"),
            self.cache,self.session))
        self.assertIn("input.dxbc",self.staged[-1])
    def test_wrong_input_never_reuses_cache(self):
        self.source.write_bytes(b"wrong")
        self.snapshot = b"cached"
        with self.assertRaises(ValueError):
            self.request()
        self.assertFalse((self.session/(KEY+".cso")).exists())
    def test_publication_lock_is_separate_and_serializes_destination(self):
        dest=self.cache/(KEY+".cso")
        checksum=dest.with_suffix(".sha256")
        barrier=Barrier(2)
        operations=[]
        failures=[]
        real_os=os
        class RecordedOS:
            def __getattr__(self,name):
                return getattr(real_os,name)
            def replace(self,src,dst):
                with self_outer.lock:
                    operations.append((Path(src).parent.name,Path(dst).suffix))
                real_os.replace(src,dst)
                if dst==dest:
                    sleep(.015)
        self_outer=self
        self.ns["os"]=RecordedOS()
        def writer(n):
            try:
                work=self.root/str(n)
                work.mkdir()
                blob=work/"output"
                stamp=work/"stamp"
                data=bytes([n])*32
                blob.write_bytes(data)
                stamp.write_text(hashlib.sha256(data).hexdigest())
                # Different source locks, same destination publication.
                source_key=KEY if n==1 else "a"*64
                with self.ns["compile_lock"](self.cache,source_key):
                    barrier.wait(timeout=5)
                    self.ns["publish_shader_pair"](self.cache,dest,checksum,blob,stamp)
            except Exception as exc:
                failures.append(exc)
        threads=[Thread(target=writer,args=(n,)) for n in (1,2)]
        for t in threads:t.start()
        for t in threads:t.join(timeout=10)
        self.assertFalse(any(t.is_alive() for t in threads))
        self.assertEqual(failures,[])
        self.assertEqual(len(operations),4)
        self.assertEqual(operations[0][0],operations[1][0])
        self.assertEqual(operations[2][0],operations[3][0])
        self.assertNotEqual(operations[0][0],operations[2][0])
        self.assertEqual(checksum.read_text(),hashlib.sha256(dest.read_bytes()).hexdigest())
    def test_source_mismatch_fails_closed(self):
        with self.assertRaises(ValueError):
            prepare(SOURCE+b"\n")

if __name__=="__main__":
    unittest.main()
