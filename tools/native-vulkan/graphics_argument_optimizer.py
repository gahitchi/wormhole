#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Private compiler normalization diagnostics for the exact shader corpus.
All candidates are disposable, independently validated, and NOT runtime
admission artifacts. No source shader, disassembly or generated code is
included in the output.
"""
from collections import Counter, defaultdict
from pathlib import Path
import re
import subprocess
import tempfile

def available_profiles():
    p = subprocess.run(["spirv-opt", "--help"], capture_output=True, text=True, timeout=15, check=True)
    help_text = p.stdout + p.stderr
    v = subprocess.run(["spirv-opt", "--version"], capture_output=True, text=True,
                       timeout=15, check=True)
    version = (v.stdout + v.stderr).strip()[:500]
    def supported(flag):
        return flag.split("=")[0] in help_text
    inline = ["--inline-entry-points-exhaustive", "--eliminate-dead-functions"]
    local = ["--private-to-local", "--scalar-replacement=256",
             "--convert-local-access-chains", "--eliminate-local-single-block",
             "--eliminate-local-single-store", "--eliminate-local-multi-store",
             "--ssa-rewrite", "--simplify-instructions", "--eliminate-dead-code-aggressive"]
    profiles = {"standard_O": ["-O"]}
    if all(supported(flag) for flag in inline):
        profiles["inline"] = inline
        available = [flag for flag in local if supported(flag)]
        if available:
            profiles["inline_scalar_ssa"] = inline + available
    return profiles, version

ID = re.compile(r"^%\d+$")
LINE = re.compile(r"^(?:(%\d+)\s+=\s+)?(Op\w+)(?:\s+(.*))?$")

def inventory(text):
    """Report direct value/pointer shapes, not a semantic dependence proof.
    Dynamic paths and unknown instructions are explicitly counted.
    """
    inst = []
    definitions = {}
    uses = defaultdict(list)
    constants = set()
    variables = {}
    chains = {}
    for raw in text.splitlines():
        # String literals and names are not needed for this inventory.
        raw = raw.strip()
        if not raw or raw.startswith(";"):
            continue
        m = LINE.match(raw)
        if not m:
            continue
        result, opcode, args = m.groups()
        operands = (args or "").split()
        i = len(inst)
        inst.append((result, opcode, operands))
        if result:
            definitions[result] = i
        for position, v in enumerate(operands):
            if ID.fullmatch(v):
                uses[v].append((i, position))
        if opcode in ("OpConstant", "OpConstantNull"):
            constants.add(result)
        if opcode == "OpVariable" and len(operands) >= 2:
            variables[result] = operands[1]
        if opcode in ("OpAccessChain", "OpInBoundsAccessChain") and len(operands) >= 2:
            chains[result] = (operands[1], operands[2:])
    def root(pointer):
        visited = set()
        dynamic = False
        while pointer in chains:
            if pointer in visited or len(visited) >= 64:
                return None, True
            visited.add(pointer)
            pointer, indices = chains[pointer]
            dynamic |= any(i not in constants for i in indices)
        return pointer, dynamic

    loads = Counter()
    storage = Counter()
    consumers = Counter()
    local_roots = set()
    for result, op, args in inst:
        if op != "OpLoad" or len(args) < 2:
            continue
        origin, dynamic = root(args[1])
        if variables.get(origin) != "PushConstant":
            continue
        loads["dynamic" if dynamic else "static"] += 1
        for i, position in uses.get(result, []):
            _, use, operands = inst[i]
            if use in ("OpName", "OpDecorate", "OpLine"):
                continue
            consumers[use] += 1
            if use == "OpStore" and position == 1 and len(operands) >= 2:
                destination, dynamic_dst = root(operands[0])
                kind = variables.get(destination, "unresolved")
                storage[kind + ("_dynamic" if dynamic_dst else "_static")] += 1
                if kind in ("Private", "Function"):
                    local_roots.add(destination)
    # Analyze every alias of a destination root, including aliases passed
    # to helpers. These are counts, not a complete pointer escape analysis.
    root_access = Counter()
    pointer_users = Counter()
    for pointer in set(variables) | set(chains):
        origin, dynamic = root(pointer)
        if origin not in local_roots:
            continue
        if pointer in chains:
            root_access["dynamic_chains" if dynamic else "constant_chains"] += 1
        for i, position in uses.get(pointer, []):
            _, opcode, operands = inst[i]
            if opcode in ("OpName", "OpDecorate", "OpMemberName", "OpEntryPoint"):
                continue
            if opcode in ("OpAccessChain", "OpInBoundsAccessChain") and position == 1:
                continue
            if opcode == "OpLoad" and position == 1:
                root_access["loads"] += 1
            elif opcode == "OpStore" and position == 0:
                root_access["stores"] += 1
            else:
                pointer_users[opcode] += 1
    opcode_counts = Counter(op for _, op, _ in inst)
    return dict(push_loads=dict(sorted(loads.items())),
                push_value_consumers=dict(sorted(consumers.items())),
                initialization_destinations=dict(sorted(storage.items())),
                local_register_roots=len(local_roots),
                local_register_accesses=dict(sorted(root_access.items())),
                other_register_pointer_uses=dict(sorted(pointer_users.items())),
                functions=opcode_counts["OpFunction"],
                calls=opcode_counts["OpFunctionCall"],
                parameters=opcode_counts["OpFunctionParameter"],
                switches=opcode_counts["OpSwitch"])

def disassemble(path):
    p = subprocess.run(["spirv-dis", "--raw-id", str(path)], capture_output=True,
                       text=True, timeout=30, check=True)
    if len(p.stdout) > 32 * 1024 * 1024:
        raise RuntimeError("disassembly extent")
    return inventory(p.stdout)

def analyze(host, role, source, profiles, qualify):
    report = {"original_inventory": disassemble(source), "profiles": {}}
    with tempfile.TemporaryDirectory(prefix="wh-argument-optimizer-") as directory:
        out = Path(directory) / "candidate.spv"
        for name, flags in profiles.items():
            row = {}
            try:
                if out.exists():
                    out.unlink()
                p = subprocess.run(["spirv-opt", "--target-env=vulkan1.3", *flags,
                                    str(source), "-o", str(out)],
                                   capture_output=True, timeout=60)
                if p.returncode != 0:
                    raise RuntimeError("optimizer exit " + str(p.returncode))
                if not out.is_file() or not 0 < out.stat().st_size <= 1048576:
                    raise RuntimeError("optimized module extent")
                # Native host validates before reflection and after any
                # additional local-memory reduction. Its result describes
                # this exact candidate, not the original module.
                row.update(qualify(host, role, out))
                row["inventory"] = disassemble(out)
                row["validated"] = True
            except (RuntimeError, subprocess.SubprocessError, OSError) as exc:
                row.update(validated=False, failure=type(exc).__name__)
            report["profiles"][name] = row
    return report

def summarize(records, profiles):
    totals = {}
    for profile in profiles:
        rows = [(record, record.get("optimizer", {}).get("profiles", {}).get(profile, {}))
                for record in records]
        valid = [(original, optimized) for original, optimized in rows if optimized.get("validated")]
        totals[profile] = dict(validated=len(valid),
            narrowed=sum(optimized["after_mask"] & ~original["before_mask"] == 0 and
                         optimized["after_words"] < original["before_words"]
                         for original, optimized in valid),
            expanded=sum(bool(optimized["after_mask"] & ~original["before_mask"])
                         for original, optimized in valid),
            unchanged=sum(optimized["after_mask"] == original["before_mask"]
                          for original, optimized in valid),
            total_calls_after=sum(optimized["inventory"]["calls"] for _, optimized in valid))
    return totals

def self_test():
    sample = """%10 = OpVariable %1 PushConstant
%11 = OpVariable %2 Private
%3 = OpConstant %4 7
%5 = OpAccessChain %6 %10 %3
%7 = OpLoad %4 %5
%8 = OpAccessChain %9 %11 %3
OpStore %8 %7
%12 = OpAccessChain %9 %11 %50
%13 = OpLoad %4 %12
%14 = OpFunctionCall %4 %90 %8
"""
    result = inventory(sample)
    assert result["push_loads"] == {"static": 1}
    assert result["initialization_destinations"] == {"Private_static": 1}
    assert result["local_register_roots"] == 1
    assert result["local_register_accesses"] == {"constant_chains": 1, "dynamic_chains": 1,
                                                "loads": 1, "stores": 1}
    assert result["other_register_pointer_uses"] == {"OpFunctionCall": 1}
    assert result["calls"] == 1
    print("V07 ARGUMENT_OPTIMIZER_INVENTORY PASS static=1 dynamic=1 call=1")

if __name__ == "__main__":
    self_test()
