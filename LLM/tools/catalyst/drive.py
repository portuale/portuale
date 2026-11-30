#!/usr/bin/env python3
"""Builds a catalyst 4.2.0 target from a spec without root, namespaces or a run: prints CONSTRUCTED
when the spec passes the same validation a real run does (arguments, arch, seed, snapshot, paths)."""
import sys, os, contextlib
import catalyst.main as m
from catalyst.base.stagebase import StageBase
from catalyst.targets.snapshot import snapshot
StageBase.run=lambda self: (print('CONSTRUCTED'), True)[1]
snapshot.run=lambda self: (print('CONSTRUCTED'), True)[1]
import catalyst.base.stagebase as sb
sb.get_repo_name = lambda p: "gentoo"
os.getuid = lambda: 0
m.namespace = lambda **k: contextlib.nullcontext()
try:
    m.main(['-c','c.conf','-f',sys.argv[1]])
except SystemExit as e:
    print("EXIT", e.code)
