#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
# CI-only isolated validation layer upgrade. Keep loader/ICD/system layer.
set -euo pipefail
out="$(realpath -m "$1")"
mkdir "$out"
curl --fail --silent --show-error --location --proto '=https' https://packages.lunarg.com/lunarg-signing-key-pub.asc -o "$out/lunarg.asc"
gpg --batch --show-keys --with-fingerprint "$out/lunarg.asc" | tee "$out/signing-key.txt"
gpg --batch --dearmor --output "$out/lunarg.gpg" "$out/lunarg.asc"
printf 'deb [arch=amd64 signed-by=%s] https://packages.lunarg.com/vulkan/1.4.309 noble main\n' "$out/lunarg.gpg" > "$out/source.list"
chmod 755 "$out"
chmod 644 "$out/lunarg.gpg" "$out/source.list"
mkdir -p "$out/lists/partial"
# Scope apt's lists and source to the signed, versioned archive, not global apt.
opts=(-o "Dir::Etc::sourcelist=$out/source.list" -o Dir::Etc::sourceparts=- -o "Dir::State::lists=$out/lists" -o APT::Get::List-Cleanup=0)
sudo apt-get "${opts[@]}" update
apt-cache "${opts[@]}" madison vulkan-validationlayers | tee "$out/versions.txt"
mapfile -t versions < <(awk -F'|' '{gsub(/^[ \t]+|[ \t]+$/,"",$2); if($2 ~ /^1\.4\.309([.~+-]|$)/) print $2}' "$out/versions.txt" | sort -u)
test "${#versions[@]}" -eq 1
(cd "$out"; apt-get "${opts[@]}" download "vulkan-validationlayers=${versions[0]}")
mapfile -t debs < <(find "$out" -maxdepth 1 -name '*.deb' -type f)
test "${#debs[@]}" -eq 1
dpkg-deb -f "${debs[0]}" Package Version Architecture | tee "$out/package.txt"
sha256sum "${debs[0]}" | tee "$out/package.sha256"
dpkg-deb -x "${debs[0]}" "$out/extracted"
python3 - "$out" <<'PY'
import json,pathlib,sys
out=pathlib.Path(sys.argv[1])
root=out/"extracted"
manifests=list(root.rglob("VkLayer_khronos_validation.json"))
libs=list(root.rglob("libVkLayer_khronos_validation.so"))
assert len(manifests)==len(libs)==1
manifest=json.loads(manifests[0].read_text())
layer=manifest["layer"]
assert layer["name"]=="VK_LAYER_KHRONOS_validation" and layer["api_version"]=="1.4.309"
layer["library_path"]=str(libs[0].resolve())
(out/"layer").mkdir()
(out/"layer"/manifests[0].name).write_text(json.dumps(manifest,indent=2)+"\n")
print("V06S VALIDATION LAYER",layer["api_version"],layer["library_path"])
PY
# Extract only; no install or loader/ICD replacement.
