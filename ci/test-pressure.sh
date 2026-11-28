#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
set -euo pipefail
cd "$(dirname "$0")/.."
build="$(mktemp -d)"
trap 'rm -rf -- "$build"' EXIT
compiler="${CXX:-g++}"
flags=(-std=c++20 -Wall -Wextra -Werror -pedantic)
if [[ "${SANITIZE:-0}" == 1 ]]; then
    flags+=(-O1 -g -fsanitize=address,undefined -fno-omit-frame-pointer)
else
    flags+=(-O2)
fi
"$compiler" --version
"$compiler" "${flags[@]}" platform/linux/pressure/test.cpp -o "$build/test"
"$compiler" "${flags[@]}" platform/linux/pressure/probe.cpp -o "$build/probe"
"$build/test"
# Live admission may deny when cgroup limits cannot be established.
status=0
"$build/probe" 0 0 1 || status=$?
[[ "$status" == 0 || "$status" == 1 ]]
status=0
"$build/probe" invalid 0 1 || status=$?
[[ "$status" == 2 ]]
echo "PASS: CLI exit contracts and native tests"
