#!/usr/bin/env python3
"""Writes crates/sestante/src/applets/catalyst_keys.rs from a catalyst 4.2.0 tree.

Usage: gen_keys.py CATALYST_SRC_DIR > crates/sestante/src/applets/catalyst_keys.rs
Needs the catalyst python dependencies (DeComp, snakeoil, ...) importable.
"""
import ast, importlib, sys

D = sys.argv[1]
sys.path.insert(0, D)
src = open(D + "/catalyst/base/stagebase.py").read()
init = [n for n in ast.walk(ast.parse(src)) if isinstance(n, ast.FunctionDef) and n.name == "__init__"][0]
strs = lambda node: [c.value for c in ast.walk(node) if isinstance(c, ast.Constant) and isinstance(c.value, str)]
aug = [s for s in init.body if isinstance(s, ast.AugAssign)][:2]
base_req = sorted(strs(aug[0].value))
base_valid = sorted(set(strs(aug[1].value)) | set(base_req))
targets = {"diskimage-stage1": "diskimage_stage1", "diskimage-stage2": "diskimage_stage2", "embedded": "embedded",
           "livecd-stage1": "livecd_stage1", "livecd-stage2": "livecd_stage2", "netboot": "netboot",
           "snapshot": "snapshot", "stage1": "stage1", "stage2": "stage2", "stage3": "stage3", "stage4": "stage4"}
arr = lambda n, l: f"pub const {n}: &[&str] = &[\n" + "".join(f'    "{x}",\n' for x in l) + "];\n"
out = ["//! Generated from catalyst 4.2.0 (`catalyst/base/stagebase.py`, `catalyst/targets/*.py`) by",
       "//! `LLM/tools/catalyst/gen_keys.py`. Do not edit by hand.\n", arr("BASE_REQUIRED", base_req), arr("BASE_VALID", base_valid)]
rows = []
for t, m in targets.items():
    cls = getattr(importlib.import_module("catalyst.targets." + m), m)
    out += [arr(m.upper() + "_REQUIRED", sorted(cls.required_values)), arr(m.upper() + "_VALID", sorted(cls.valid_values))]
    rows.append((t, m.upper()))
out.append("/// `(target, own required keys, own valid keys)`; the base lists apply to every target but `snapshot`.\n"
           "pub const TARGETS: &[(&str, &[&str], &[&str])] = &[\n"
           + "".join(f'    ("{t}", {n}_REQUIRED, {n}_VALID),\n' for t, n in rows) + "];\n")
print("\n".join(out))
