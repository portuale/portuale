#!/usr/bin/env python3
"""Records what catalyst 4.2.0's `chroot_setup` writes, as test data for `catalyst --setup`.

Usage: compare_setup.py SCRATCH_DIR OUT_DIR
For each case it builds a real stage object (no root, no namespace), puts the case's make.conf in
its chroot, calls the real `chroot_setup()` and stores the files it wrote next to the inputs:
OUT_DIR/<case>/{spec,conf,arch.toml,seed.make.conf,expected.make.conf[,expected.binrepos.conf,
expected.sandbox]}. crates/sestante's unit test `catalyst_setup::tests::real_catalyst_cases` reads
them and must produce the same files. Re-run this only when catalyst changes.
"""
import contextlib, os, shutil, sys

S, OUT = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
sys.path.insert(0, "/usr/lib/python3.14/site-packages")
import catalyst.main as m
import catalyst.base.stagebase as sb
from catalyst.base.stagebase import StageBase

BASE = ("subarch: amd64\nrel_type: default\nprofile: default/linux/amd64/23.0\n"
        "snapshot_treeish: abc123\nsource_subpath: default/stage3-amd64-1\nversion_stamp: 1\n")
ARCH = '[amd64.amd64]\nCOMMON_FLAGS = "-O2 -pipe"\nCHOST = "x86_64-pc-linux-gnu"\n'
CASES = {
    "plain-stage1": dict(target="stage1"),
    "stage3-seed-flags": dict(target="stage3", seed='CFLAGS="-O3"\nCXXFLAGS="${COMMON_FLAGS}"\nLDFLAGS="-Wl,-O1"\nCBUILD="x86_64-pc-linux-gnu"\nCHOST="seedhost"\n'),
    "stage1-spec-flags": dict(target="stage1", extra="cflags: -O1 -g\nchost: spec-linux\ncommon_flags: -Os\n", seed='CFLAGS="-O3"\nCHOST="seedhost"\n'),
    "bindist-dirs": dict(target="stage3", conf='options = ["bindist", "autoresume"]\ntarget_distdir = "/dist"\ntarget_pkgdir = "/pkg"\n'),
    "hostuse": dict(target="stage1", arch=ARCH + 'HOSTUSE = [ "mmx", "sse",]\n[amd64.amd64.HOSTUSEEXPAND]\nCPU_FLAGS_X86 = [ "mmx", "sse",]\nVIDEO_CARDS = [ "fbdev",]\n'),
    "stage4-use": dict(target="stage4", extra="stage4/packages: a/b\nstage4/use: zed alpha\n"),
    "binrepos": dict(target="stage3", conf='options = []\nbinhost = "https://h/"\njobserver-fifo = "/fifo"\n', extra="binrepo_path: x/y\n"),
}

def repo_name(p):
    return "gentoo"
sb.get_repo_name = repo_name
os.getuid = lambda: 0
m.namespace = lambda **k: contextlib.nullcontext()

def run_case(name, c):
    d = f"{S}/{name}"
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(f"{d}/share/arch"); os.makedirs(f"{d}/store/snapshots"); os.makedirs(f"{d}/store/builds/default"); os.makedirs(f"{d}/dist")
    arch = c.get("arch", ARCH)
    open(f"{d}/share/arch/amd64.toml", "w").write(arch)
    open(f"{d}/store/snapshots/gentoo-abc123.sqfs", "w").write("x")
    open(f"{d}/store/builds/default/stage3-amd64-1.tar.xz", "w").write("x")
    conf = c.get("conf", 'options = []\n')
    open(f"{d}/c.conf", "w").write(f'storedir = "{d}/store"\nsharedir = "{d}/share"\ndistdir = "{d}/dist"\n{conf}')
    spec = f"target: {c['target']}\n{BASE}{c.get('extra', '')}"
    open(f"{d}/t.spec", "w").write(spec)
    result = {}
    def go(self):
        chroot = str(self.settings["chroot_path"])
        os.makedirs(f"{chroot}/etc/portage", exist_ok=True)
        if "seed" in c:
            open(f"{chroot}/etc/portage/make.conf", "w").write(c["seed"])
        open(f"{chroot}/etc/hosts", "w").write("old\n")
        self.chroot_setup()
        for rel, key in (("etc/portage/make.conf", "make.conf"), ("etc/portage/binrepos.conf/gentoo.conf", "binrepos.conf"), ("etc/sandbox.d/99catalyst", "sandbox")):
            if os.path.exists(f"{chroot}/{rel}"):
                result[key] = open(f"{chroot}/{rel}").read()
        return True
    StageBase.run = go
    try:
        m.main(["-c", f"{d}/c.conf", "-f", f"{d}/t.spec"])
    except SystemExit:
        pass
    out = f"{OUT}/{name}"
    shutil.rmtree(out, ignore_errors=True); os.makedirs(out)
    open(f"{out}/spec", "w").write(spec)
    open(f"{out}/conf", "w").write(conf)
    open(f"{out}/arch.toml", "w").write(arch)
    if "seed" in c:
        open(f"{out}/seed.make.conf", "w").write(c["seed"])
    for k, v in result.items():
        open(f"{out}/expected.{k}", "w").write(v)
    print(name, sorted(result))

for n, c in CASES.items():
    # CompressMap pops a key of a shared dict, so one stage object per process.
    sys.stdout.flush()
    if os.fork() == 0:
        run_case(n, c)
        os._exit(0)
    os.wait()
