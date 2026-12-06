#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Opt-in ordinary/split-ABI runtime compiler for exact local graphics requests.

Input: three length-prefixed root/VS/PS blobs from native-host.
Output: one WHPSO2 package, or no bytes and nonzero exit.
Use only a pinned local compiler. The native host independently validates
the response and creates the physical pipeline. The split route supplies
only candidates to the existing argument verifier. No retail draw claim,
remote fetch. An explicitly configured private cache retains exact local packages.
"""
import os
import re
import fcntl
import json
import stat
import time
from pathlib import Path
import struct
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from captured_graphics_abi import pack_semantic, semantic_map, stage_info, unpack_package
from qualify_leonida_compiler import PIN, TREE, TRANSLATOR, git, acquire_cache_lock
from prepare_captured_graphics_library import bounded, choose, manifest_candidates, sha
from replay_title_pipelines import require

MAX = 1024 * 1024
MAX_REQUEST = 12 + 3 * MAX
MAX_PACKAGE = 5 * MAX + 36 + 76 * 32
CACHE_BYTES = 64 * MAX
CACHE_ENTRIES = 512

def request(data):
    require(12 <= len(data) <= MAX_REQUEST, "graphics request extent")
    sizes = struct.unpack_from("<3I", data)
    require(all(0 < n <= MAX for n in sizes) and 12 + sum(sizes) == len(data),
            "graphics request lengths")
    root, vs, ps = sizes
    return (data[12:12+root], data[12+root:12+root+vs], data[-ps:])

def configured_path(name, *, directory=False, required=True):
    value = os.environ.get(name)
    if not value and not required:
        return None
    require(bool(value), name + " is not configured")
    path = Path(value)
    require(path.is_absolute(), name + " must be absolute")
    path = path.resolve(strict=True)
    require(path.is_dir() if directory else path.is_file(), name + " is unavailable")
    return path

def exact_stage_modules(stages, manifest, *, partial=False):
    originals = {(role, sha(blob)): blob for role, blob in stages.items()}
    variants = {key: [] for key in originals}
    for key, row in manifest_candidates(manifest, originals):
        # A manifest alone is not sufficient. Require the corresponding
        # exact-decoder, pinned-compiler and validated module receipt.
        if row.get("pinned_register_contract") is True:
            variants[key].append(row)
    result = {}
    for key, original in originals.items():
        row, reason = choose(original, variants[key])
        if row is None and partial:
            # Only the fixed selection category is emitted; no local path
            # or original shader data enters the log.
            print(f"V07 GRAPHICS_STAGE_REJECT role={key[0]} reason={reason}",file=sys.stderr)
            continue
        require(row is not None, key[0] + " compiler selection: " + reason)
        module = bounded(Path(row["module"]))
        require(sha(module) == row["module_sha256"], "compiler module changed")
        result[key[0]]=module
    return result

def exact_modules(vs, ps, manifest):
    result=exact_stage_modules({"vs":vs,"ps":ps},manifest)
    return result["vs"],result["ps"]

def graphics_package(parts, modules, *, split=False):
    root, vs, ps = parts
    vm, fm = modules
    vi, fi = stage_info(vm), stage_info(fm)
    require(vi["model"] == 0 and fi["model"] == 4, "graphics stage mismatch")
    # The translated module identity does not depend on the caller's
    # execution route. None is cache construction/validation only.
    if split is not None:
        require(bool(vi["push"] or fi["push"]) == split,
                "split_argument_abi_required" if not split else "ordinary_argument_abi_required")
    try:
        wire = semantic_map(vs, vm)
    except RuntimeError:
        # exact_modules has already established the pinned compiler receipt.
        wire = semantic_map(vs, vm, pinned_register_contract=True)
    return pack_semantic((root, vs, ps, vm, fm), wire)

def compiler_inputs():
    source = configured_path("WORMHOLE_NATIVE_GRAPHICS_JIT_SOURCE", directory=True)
    helper = configured_path("WORMHOLE_NATIVE_GRAPHICS_JIT_XDAT_HELPER", required=False)
    receipt = configured_path("WORMHOLE_NATIVE_GRAPHICS_JIT_XDAT_RECEIPT", required=False)
    require((helper is None) == (receipt is None), "XDAT helper and receipt must be paired")
    return source, helper, receipt

def compile_stage_modules(stages, inputs, *, partial=False):
    require(bool(stages) and set(stages)<= {"vs","ps"},"invalid stage request")
    source, helper, receipt = inputs
    with tempfile.TemporaryDirectory(prefix="wormhole-graphics-jit-") as directory:
        work = Path(directory)
        out = work / "qualified"
        tool = Path(__file__).resolve().with_name("qualify_title_shader_corpus.py")
        cmd = [sys.executable, "-E", "-B", str(tool), "--source", str(source),
               "--limit", str(len(stages)), "--translate", "--retain-candidates",
               "--independent-llvm", "--nop-literal-prefix", "--summary-only",
               "--out", str(out)]
        for role,blob in stages.items():
            filename=work/(role+".dxbc")
            filename.write_bytes(blob)
            cmd.extend(["--shader",role+"="+str(filename)])
        if helper is not None:
            cmd.extend(["--xdat-helper", str(helper), "--xdat-receipt", str(receipt)])
        # Leave headroom under the host's outer 180-second process deadline.
        status = subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                timeout=150, check=False).returncode
        if status:
            receipt_path=out/"receipt.json"
            if receipt_path.is_file():
                report=json.loads(bounded(receipt_path,16*MAX))
                # Print counts only: the report contains private original shader identities.
                census=report.get("corpus_census",{})
                print("V07 GRAPHICS_JIT_TRANSLATION_SUMMARY "
                      f"exit={status} processed={int(report.get('processed',0))} "
                      f"validated={int(census.get('validated_original_stage_shaders',0))}",
                      file=sys.stderr)
            # Exit 1 is the corpus tool's normal incomplete-qualification
            # status. Keep only independently corroborated successful stages.
            # Other failures (including termination) never produce cache data.
            if not partial or status!=1 or not receipt_path.is_file():
                raise RuntimeError("translation_not_qualified")
            require(report.get("scope")=="original_local_shader_corpus_analysis" and
                    (report.get("compiler_pin"),report.get("compiler_tree"),report.get("translator_blob"))==(PIN,TREE,TRANSLATOR) and
                    report.get("processed")==len(stages) and report.get("unique_shaders")==len(stages),
                    "translation_not_qualified")
        return exact_stage_modules(stages,out / "candidates" / "manifest.json",partial=partial)

def stage_envelope(role, original, module):
    require(role in ("vs","ps") and 0<len(module)<=MAX,"stage cache extent")
    body=b"WHSTG1\0\0"+role.encode("ascii")+sha(original).encode("ascii")+module
    return sha(body).encode("ascii")+body

def validate_stage(raw, role, original):
    require(len(raw)>138 and len(raw)<=138+MAX and raw[:64]==sha(raw[64:]).encode("ascii"),
            "stage cache integrity")
    require(raw[64:72]==b"WHSTG1\0\0" and raw[72:74]==role.encode("ascii") and
            raw[74:138]==sha(original).encode("ascii"),"stage cache identity")
    module=raw[138:]
    require(stage_info(module)["model"]==(0 if role=="vs" else 4),"graphics stage mismatch")
    return module

def stage_modules_cached(stages, inputs, root, seed, fingerprint):
    # Caller holds the active cache lock. Individual stages are keyed by
    # their exact original bytes and compiler configuration, independent
    # of root signature, partner shader, pipeline state and ABI route.
    result={};missing={};paths={}
    for role,blob in stages.items():
        key=cache_identity((b"WHSTAGE1:"+role.encode("ascii"),blob),None,inputs,fingerprint=fingerprint)
        path=root/(key+".whstage")
        paths[role]=path
        candidates=[path]+([seed/path.name] if seed is not None else [])
        existing=next((p for p in candidates if p.exists() or p.is_symlink()),None)
        if existing is None:missing[role]=blob
        else:result[role]=validate_stage(private_file(existing),role,blob)
    if missing:
        compiled=compile_stage_modules(missing,inputs,partial=True)
        require(set(compiled)<=set(missing),"stage translation inventory")
        for role,module in compiled.items():
            raw=stage_envelope(role,missing[role],module)
            result[role]=validate_stage(raw,role,missing[role])
            store_cache(root,paths[role],raw)
    print(f"V07 GRAPHICS_STAGE_CACHE reused={len(stages)-len(missing)} compiled={len(result)-(len(stages)-len(missing))} rejected={len(stages)-len(result)}",file=sys.stderr)
    require(set(result)==set(stages),"translation_not_qualified")
    return result

def compile_exact(parts, *, split=False, inputs=None, cache_root=None, seed=None, fingerprint=None):
    inputs=inputs if inputs is not None else compiler_inputs()
    stages={"vs":parts[1],"ps":parts[2]}
    result=(stage_modules_cached(stages,inputs,cache_root,seed,fingerprint)
            if cache_root is not None else compile_stage_modules(stages,inputs))
    return graphics_package(parts,(result["vs"],result["ps"]),split=split)

def compiler_fingerprint(inputs):
    source, helper, receipt = inputs
    require(git(source, "rev-parse", PIN+"^{tree}", PIN+":tools/rdna2spirv.py",
                timeout=10).decode().splitlines() == [TREE,TRANSLATOR],
            "graphics compiler source identity mismatch")
    tool_dir = Path(__file__).resolve().parent
    # Invalidate on any local bridge/decode/qualification change. A cache
    # hit still passes the host's independent SPIR-V and ABI checks.
    scripts = {p.name: sha(bounded(p, 4*MAX)) for p in sorted(tool_dir.glob("*.py"))}
    versions = {}
    for tool in ("spirv-val", "spirv-as", "llvm-mc"):
        versions[tool] = subprocess.check_output([tool, "--version"],timeout=10).decode("utf-8")
    config = dict(schema=3, pin=PIN, tree=TREE, translator=TRANSLATOR,
                  python=sys.version, scripts=scripts, tools=versions,
                  xdat=[sha(bounded(p,128*MAX)) for p in (helper,receipt) if p is not None])
    return sha(json.dumps(config,sort_keys=True,separators=(",",":")).encode())

def cache_identity(parts, split, inputs, *, fingerprint=None):
    if fingerprint is None:fingerprint=compiler_fingerprint(inputs)
    return sha(json.dumps([fingerprint,*map(sha,parts)],separators=(",",":")).encode())

def private_file(path):
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC | os.O_NONBLOCK)
    try:
        info = os.fstat(fd)
        require(stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid()
                and info.st_nlink == 1 and not info.st_mode & 0o077,
                "unsafe graphics cache file")
        require(0 < info.st_size <= MAX_PACKAGE+64, "cache file extent")
        with os.fdopen(fd,"rb",closefd=False) as stream:
            data = stream.read(MAX_PACKAGE+65)
        require(len(data)==info.st_size,"cache file changed")
        return data
    finally:
        os.close(fd)

def validate_cached(raw, parts, split):
    require(len(raw)>64 and raw[:64]==sha(raw[64:]).encode("ascii"),
            "graphics cache integrity")
    package = raw[64:]
    blobs = unpack_package(package)
    require(package.startswith(b"WHPSO2\0\0") and len(blobs)==6 and tuple(blobs[:3])==parts,
            "graphics cache identity")
    # Reconstruct the exact semantic map and stage route before returning.
    require(graphics_package(parts,tuple(blobs[3:5]),split=split)==package,
            "graphics cache ABI mismatch")
    return package

def cache_directory(root, *, create=False):
    require(root.is_absolute(),"graphics cache must be absolute")
    if create:
        root.mkdir(mode=0o700,parents=True,exist_ok=True)
    metadata=root.lstat()
    require(stat.S_ISDIR(metadata.st_mode) and metadata.st_uid==os.getuid()
            and not metadata.st_mode & 0o077,"graphics cache must be private")

def cache_lock(root):
    fd=os.open(root/".lock",os.O_CREAT|os.O_RDWR|os.O_NOFOLLOW|os.O_CLOEXEC|os.O_NONBLOCK,0o600)
    lock=os.fdopen(fd,"rb+")
    try:
        info=os.fstat(lock.fileno())
        require(stat.S_ISREG(info.st_mode) and info.st_uid==os.getuid()
                and info.st_nlink==1 and not info.st_mode&0o077,"unsafe graphics cache lock")
        acquire_cache_lock(lock,fcntl.LOCK_EX,time.monotonic()+15)
        return lock
    except BaseException:
        lock.close()
        raise

def store_cache(root,path,raw):
    entries=list(root.glob("*.whpso"))+list(root.glob("*.whstage"))
    used=sum(p.lstat().st_size for p in entries)
    if len(entries)>=CACHE_ENTRIES or used+len(raw)>CACHE_BYTES:
        return False
    name=None
    try:
        with tempfile.NamedTemporaryFile(dir=root,prefix=".pending-",delete=False) as out:
            name=Path(out.name)
            out.write(raw);out.flush();os.fsync(out.fileno())
        os.replace(name,path)
    finally:
        if name is not None and name.exists():name.unlink()
    return True

def promote_cache(local,shared):
    """Run only outside the title's read-only root mount.
    Reuse exact keyed package bytes; the next compiler invocation still
    checks original identity, ABI, and integrity. Never replace a hit."""
    if not local.exists():return 0
    cache_directory(local)
    cache_directory(shared,create=True)
    require(local.resolve()!=shared.resolve(),"cache promotion identity")
    count=0
    with cache_lock(shared):
        entries=list(local.glob("*.whstage"))+list(local.glob("*.whpso"))
        for entry in sorted(entries,key=lambda p:(p.suffix!=".whstage",p.name))[:CACHE_ENTRIES]:
            if not re.fullmatch(r"[a-f0-9]{64}\.(whpso|whstage)",entry.name):continue
            path=shared/entry.name
            if path.exists() or path.is_symlink():continue
            raw=private_file(entry)
            magic=b"WHSTG1\0\0" if entry.suffix==".whstage" else b"WHPSO2\0\0"
            require(len(raw)>64 and raw[:64]==sha(raw[64:]).encode("ascii") and
                    raw[64:].startswith(magic),"cache promotion integrity")
            if store_cache(shared,path,raw):count+=1
    return count

def cached_compile(parts, *, split=False, inputs=None):
    configured = os.environ.get("WORMHOLE_NATIVE_GRAPHICS_JIT_CACHE")
    if not configured:
        return compile_exact(parts,split=split,inputs=inputs)
    inputs = inputs if inputs is not None else compiler_inputs()
    root = Path(configured)
    cache_directory(root,create=True)
    fingerprint=compiler_fingerprint(inputs)
    key=cache_identity(parts,None,inputs,fingerprint=fingerprint)
    path=root/(key+".whpso")
    # Serialize writers and capacity accounting; the process supervisor
    # bounds total wait. No partial entries are visible to readers.
    with cache_lock(root):
        if path.exists() or path.is_symlink():
            result=validate_cached(private_file(path),parts,split)
            print("V07 GRAPHICS_JIT_CACHE HIT",file=sys.stderr)
            return result
        seed=os.environ.get("WORMHOLE_NATIVE_GRAPHICS_JIT_CACHE_SEED")
        seed_root=Path(seed) if seed else None
        if seed_root is not None:
            cache_directory(seed_root)
            seed_path=seed_root/path.name
            if seed_path.exists() or seed_path.is_symlink():
                result=validate_cached(private_file(seed_path),parts,split)
                print("V07 GRAPHICS_JIT_CACHE HIT readonly_seed=1",file=sys.stderr)
                return result
        # Save a qualified translation even if the caller requested the
        # wrong execution ABI. A later split/ordinary request reuses the
        # exact package, but only the correct route receives output.
        package=compile_exact(parts,split=None,inputs=inputs,cache_root=root,seed=seed_root,fingerprint=fingerprint)
        raw=sha(package).encode("ascii")+package
        require(validate_cached(raw,parts,None)==package,"fresh cache validation")
        stored=store_cache(root,path,raw)
        print(f"V07 GRAPHICS_JIT_CACHE MISS stored={int(stored)}",file=sys.stderr)
        return validate_cached(raw,parts,split)

def self_test():
    from unittest.mock import patch
    from captured_graphics_abi import unpack_package
    parts = (b"root", b"vs", b"ps")
    data = struct.pack("<3I", *map(len, parts)) + b"".join(parts)
    assert request(data) == parts
    for bad in (b"", data[:-1], data+b"x", struct.pack("<3I", 0, 2, 2)+b"vsps",
                struct.pack("<3I", MAX+1, 2, 2)+b"vsps"):
        try:
            request(bad)
        except RuntimeError:
            pass
        else:
            raise AssertionError("malformed request accepted")
    modules = (b"module-vs", b"module-ps")
    with patch(__name__+".stage_info", side_effect=[{"model":0,"push":False},{"model":4,"push":False}]), \
         patch(__name__+".semantic_map", return_value=struct.pack("<I",0)):
        assert unpack_package(graphics_package(parts, modules))[:5] == [*parts, *modules]
    for reports in ([{"model":0,"push":True},{"model":4,"push":False}],
                    [{"model":0,"push":False},{"model":0,"push":False}]):
        with patch(__name__+".stage_info", side_effect=reports):
            try:
                graphics_package(parts, modules)
            except RuntimeError:
                pass
            else:
                raise AssertionError("incompatible ABI or stage accepted")
    with patch(__name__+".stage_info", side_effect=[{"model":0,"push":True},{"model":4,"push":False}]), \
         patch(__name__+".semantic_map", return_value=struct.pack("<I",0)):
        assert unpack_package(graphics_package(parts, modules, split=True))[:5] == [*parts, *modules]
    with patch(__name__+".stage_info", side_effect=[{"model":0,"push":False},{"model":4,"push":False}]):
        try:
            graphics_package(parts, modules, split=True)
        except RuntimeError:
            pass
        else:
            raise AssertionError("ordinary pair admitted to split route")
    key = ("vs", sha(parts[1]))
    with patch(__name__+".manifest_candidates", return_value=[(key, {"pinned_register_contract":False})]), \
         patch(__name__+".choose", return_value=(None,"missing_matching_candidate")) as selection:
        try:
            exact_modules(parts[1], parts[2], Path("unused"))
        except RuntimeError:
            assert selection.call_args.args[1] == []
        else:
            raise AssertionError("unproven candidate accepted")
    # Synthetic package transport tests isolate the cache from the local
    # proprietary inputs and the external decoder. Never claim translation.
    with tempfile.TemporaryDirectory() as tmp:
        cache=Path(tmp)/"cache"
        with patch.dict(os.environ,{"WORMHOLE_NATIVE_GRAPHICS_JIT_CACHE":str(cache)}), \
             patch(__name__+".compiler_fingerprint",return_value="test-compiler"), \
             patch(__name__+".cache_identity",return_value="a"*64), \
             patch(__name__+".stage_info",side_effect=lambda m:{"model":0 if m==modules[0] else 4,"push":False}), \
             patch(__name__+".semantic_map",return_value=struct.pack("<I",0)):
            package=graphics_package(parts,modules)
            with patch(__name__+".compile_exact",return_value=package) as compiler:
                assert cached_compile(parts,inputs=(None,None,None))==package
                assert cached_compile(parts,inputs=(None,None,None))==package
                assert compiler.call_count==1
            entry=cache/("a"*64+".whpso")
            shared=Path(tmp)/"shared"
            assert promote_cache(cache,shared)==1
            assert promote_cache(cache,shared)==0
            with patch.dict(os.environ,{"WORMHOLE_NATIVE_GRAPHICS_JIT_CACHE":str(Path(tmp)/"new-run"),
                                       "WORMHOLE_NATIVE_GRAPHICS_JIT_CACHE_SEED":str(shared)}),patch(__name__+".compile_exact") as compiler:
                assert cached_compile(parts,inputs=(None,None,None))==package
                assert compiler.call_count==0
            entry.write_bytes(entry.read_bytes()[:-1]+b"X")
            try:cached_compile(parts,inputs=(None,None,None))
            except RuntimeError:pass
            else:raise AssertionError("corrupt graphics cache admitted")
            entry.unlink()
            entry.symlink_to("/dev/null")
            try:cached_compile(parts,inputs=(None,None,None))
            except OSError:pass
            else:raise AssertionError("cache symlink admitted")
            entry.unlink()
            with patch(__name__+".CACHE_BYTES",1),patch(__name__+".compile_exact",return_value=package):
                assert cached_compile(parts,inputs=(None,None,None))==package
                assert not entry.exists()
    with tempfile.TemporaryDirectory() as tmp:
        with patch.dict(os.environ,{"WORMHOLE_NATIVE_GRAPHICS_JIT_CACHE":str(Path(tmp)/"routes")}), \
             patch(__name__+".compiler_fingerprint",return_value="test-compiler"), \
             patch(__name__+".cache_identity",return_value="b"*64), \
             patch(__name__+".stage_info",side_effect=lambda m:{"model":0 if m==modules[0] else 4,"push":m==modules[0]}), \
             patch(__name__+".semantic_map",return_value=struct.pack("<I",0)):
            package=graphics_package(parts,modules,split=None)
            with patch(__name__+".compile_exact",return_value=package) as compiler:
                try:cached_compile(parts,split=False,inputs=(None,None,None))
                except RuntimeError as e:assert str(e)=="split_argument_abi_required"
                else:raise AssertionError("ordinary route received split package")
                assert cached_compile(parts,split=True,inputs=(None,None,None))==package
                assert compiler.call_count==1
                assert compiler.call_args.kwargs["split"] is None
            try:cached_compile(parts,split=False,inputs=(None,None,None))
            except RuntimeError as e:assert str(e)=="split_argument_abi_required"
            else:raise AssertionError("cached wrong route admitted")
    with tempfile.TemporaryDirectory() as tmp:
        root=Path(tmp)/"stage-cache";root.mkdir(mode=0o700)
        seed=Path(tmp)/"stage-seed"
        # Deliberately change both root and fragment; the vertex is exact.
        # The fixture exercises cache transport, not real translation.
        def translate(stages,inputs,*,partial=False):
            return {role:b"compiled-"+role.encode()+b":"+blob for role,blob in stages.items()}
        def reflect(module):
            return {"model":0 if module.startswith(b"compiled-vs:") else 4,"push":False}
        with patch(__name__+".compile_stage_modules",side_effect=translate) as compiler, \
             patch(__name__+".stage_info",side_effect=reflect):
            first=stage_modules_cached({"vs":b"v1","ps":b"p1"},(None,None,None),root,None,"test")
            second=stage_modules_cached({"vs":b"v1","ps":b"p2"},(None,None,None),root,None,"test")
            assert compiler.call_count==2 and compiler.call_args.args[0]=={"ps":b"p2"}
            assert first["vs"]==second["vs"] and first["ps"]!=second["ps"]
            assert promote_cache(root,seed)==3
            new=Path(tmp)/"new-stage-cache";new.mkdir(mode=0o700)
            assert stage_modules_cached({"vs":b"v1","ps":b"p2"},(None,None,None),new,seed,"test")==second
            assert compiler.call_count==2
            raw=stage_envelope("vs",b"v1",first["vs"])
            for corrupt,role,original in ((raw[:-1]+b"!", "vs", b"v1"),(raw,"ps",b"v1"),(raw,"vs",b"v2")):
                try:validate_stage(corrupt,role,original)
                except RuntimeError:pass
                else:raise AssertionError("invalid stage cache accepted")
    with tempfile.TemporaryDirectory() as tmp:
        root=Path(tmp)/"partial-cache";root.mkdir(mode=0o700)
        with patch(__name__+".compile_stage_modules",side_effect=[
                {"vs":b"compiled-vs:v1"}, {"ps":b"compiled-ps:p2"}]) as compiler, \
             patch(__name__+".stage_info",side_effect=reflect):
            try:stage_modules_cached({"vs":b"v1","ps":b"bad"},(None,None,None),root,None,"test")
            except RuntimeError as e:assert str(e)=="translation_not_qualified"
            else:raise AssertionError("incomplete pair admitted")
            assert len(list(root.glob("*.whstage")))==1
            result=stage_modules_cached({"vs":b"v1","ps":b"p2"},(None,None,None),root,None,"test")
            assert result=={"vs":b"compiled-vs:v1","ps":b"compiled-ps:p2"}
            assert compiler.call_args.args[0]=={"ps":b"p2"}
            assert compiler.call_count==2
    print("V07 GRAPHICS_STAGE_PARTIAL_CACHE PASS rejected_pair=1 retained_stage=1 exact_reuse=1")
    print("V07 GRAPHICS_STAGE_CACHE PASS unique_stages=3 exact_reuse=3 negatives=3")
    print("V07 GRAPHICS_JIT SHARED_ROUTE_CACHE PASS translate=1 wrong_route_reject=2 exact_reuse=1")
    print("V07 GRAPHICS_JIT SELF_TEST PASS malformed=5 incompatible=3 unproven=1 ordinary=1 split=1 cache_hit=1 cache_negatives=2 capacity=1 synthetic_only=1")

def main():
    if sys.argv[1:] == ["--self-test"]:
        self_test()
        return 0
    require(sys.argv[1:] in ([], ["--split"]), "unexpected compiler arguments")
    os.umask(0o077)
    parts = request(sys.stdin.buffer.read(MAX_REQUEST+1))
    package = cached_compile(parts, split=sys.argv[1:] == ["--split"])
    require(0 < len(package) <= MAX_PACKAGE, "graphics compiler output extent")
    sys.stdout.buffer.write(package)
    sys.stdout.buffer.flush()
    return 0

if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, RuntimeError, ValueError, UnicodeError, KeyError, TypeError,
            struct.error, subprocess.TimeoutExpired) as exc:
        # Do not echo original program bytes or local private paths.
        # Emit errno, not private filenames or game inputs.
        detail=f" errno={exc.errno}" if isinstance(exc,OSError) else ""
        if isinstance(exc,RuntimeError):
            message=str(exc)
            # Fixed diagnostics only; never print paths, command arguments, or input data.
            known=("translation_not_qualified","split_argument_abi_required","ordinary_argument_abi_required",
                   "graphics compiler source identity mismatch","graphics cache must be private","cache file extent",
                   "graphics cache integrity","graphics cache ABI mismatch","graphics cache identity",
                   "graphics request lengths","graphics request extent","graphics stage mismatch","compiler module changed")
            if message in known:detail=" reason="+message.replace(" ","_")
            elif message.startswith(("vs compiler selection: ","ps compiler selection: ")):
                detail=" reason=stage_selection_"+message[:2]
        print("V07 GRAPHICS_JIT REJECT: "+type(exc).__name__+detail, file=sys.stderr)
        sys.exit(1)
