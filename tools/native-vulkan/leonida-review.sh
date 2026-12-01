#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
# V00 public-source review only: no title assets or private project archives.
set -Eeuo pipefail
PIN=05b8a67a96c16eb026177cc0d9278a9fba4d7a39
OUT="$(mktemp -d "$HOME/wormhole-v00-source.XXXXXXXX")"
echo "receipts=$OUT"
if (( $# > 1 )); then echo 'Usage: leonida-review.sh [EXISTING_LEONIDA_GIT_REPO]' >&2; exit 2; fi
if (( $# == 1 )); then
  SRC="$(realpath "$1")"
  git -C "$SRC" cat-file -e "$PIN^{commit}"
else
  SRC="$OUT/source"
  git init -q "$SRC"
  git -C "$SRC" fetch --no-tags --depth=1 https://git.tuxy.dev/tuxy/Leonida.git "$PIN"
  git -C "$SRC" cat-file -e "$PIN^{commit}"
fi
git -C "$SRC" show -s --format='%H%n%T%n%cs%n%s' "$PIN" > "$OUT/revision.txt"
git -C "$SRC" ls-tree -r -l "$PIN" > "$OUT/tree.txt"
# Export only selected tracked public source paths; no working-tree data.
python3 - "$SRC" "$PIN" "$OUT" <<'PY'
import hashlib, json, pathlib, re, subprocess, sys
src,pin,out=sys.argv[1:]; out=pathlib.Path(out)
raw=subprocess.check_output(["git","-C",src,"ls-tree","-r","-z",pin])
chosen=[]
for entry in raw.split(b"\0"):
    if not entry: continue
    meta,path=entry.split(b"\t",1)
    mode,kind,oid=meta.decode().split()
    path=path.decode("utf-8","strict")
    if mode not in ("100644","100755") or kind!="blob": continue
    p=pathlib.PurePosixPath(path); name=p.name.lower()
    if p.is_absolute() or ".." in p.parts: raise SystemExit("unsafe tree path")
    # Selected files needed for licensing, build wiring, shader/runtime contract.
    pick=(name.startswith(("license","copying","notice"))
          or name in ("cmakelists.txt","cargo.toml","meson.build","makefile")
          or (path.startswith(("runtime/","tools/","docs/","tests/")) and
              re.search(r"vulkan|spirv|rdna2|shader.abi|descriptor|d3d12|xmem|xg.layout",path,re.I)
              and p.suffix.lower() in (".c",".cpp",".cc",".h",".hpp",".rs",".py",".md",".txt",".cmake",".toml",".json")))
    if not pick: continue
    size=int(subprocess.check_output(["git","-C",src,"cat-file","-s",oid]))
    if size>2*1024*1024: continue
    chosen.append((path,oid,size))
if sum(x[2] for x in chosen)>20*1024*1024: raise SystemExit("selected source exceeds 20 MiB review limit")
manifest=[]
for path,oid,size in chosen:
    data=subprocess.check_output(["git","-C",src,"cat-file","blob",oid])
    if len(data)!=size: raise SystemExit("size mismatch")
    dst=out/"public-source"/path;dst.parent.mkdir(parents=True,exist_ok=True);dst.write_bytes(data)
    manifest.append({"path":path,"blob":oid,"bytes":size,"sha256":hashlib.sha256(data).hexdigest()})
(out/"manifest.json").write_text(json.dumps({"revision":pin,"files":manifest},indent=2)+"\n")
print("selected public source files:",len(manifest))
if not manifest: raise SystemExit("no source found")
PY
tar -czf "$OUT/leonida-public-review.tar.gz" -C "$OUT" revision.txt tree.txt manifest.json public-source
echo "Return $OUT/leonida-public-review.tar.gz"
