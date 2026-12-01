#!/usr/bin/env python3
"""Records what catalyst 4.2.0's `clean` and `capture` do, as test data for `catalyst --finish`.

Usage: compare_finish.py SCRATCH_DIR OUT_DIR
For each case it builds a real stage object (no root, no namespace), fills its chroot with the
files listed in the case, calls the real `clean()` and stores the tree that is left plus the
make.conf it wrote: OUT_DIR/<case>/{spec,conf,arch.toml,before,expected.tree[,expected.make.conf]}.
`before` lists the files made before the run, one `path=content` per line (the content has no newline). Then it records the command line of `capture` for every compression mode in
OUT_DIR/capture-commands. crates/sestante's unit tests in `catalyst_finish` read these files and
must give the same results. Re-run this only when catalyst changes.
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
COMMON = [
    "etc/machine-id=id", "etc/resolv.conf=ns", "etc/sandbox.d/99catalyst=w",
    "var/tmp/a=1", "var/tmp/dir/b=2", "tmp/c=3", "etc/hosts=new", "etc/hosts.catalyst=old",
    "etc/portage/make.conf=CHOST=\"x86_64-pc-linux-gnu\"", "etc/portage/patches/p.patch=x", "etc/fstab-=old",
    "etc/fstab=keep", "etc/portage/repos.conf/gentoo.conf=[gentoo]",
    "etc/portage/repos.conf/mine.conf=[mine]", "var/db/repos/gentoo/metadata/layout.conf=x",
    "var/db/repos/mine/x=1", "bin/sh=shell", "bin/sh.catalyst=orig",
    "etc/portage/package.use/zz/pfx=1", "etc/portage/package.use/other=2",
]
CASES = {
    "stage3": dict(target="stage3", before=COMMON, extra="interpreter: /bin/sh"),
    "stage1": dict(target="stage1", before=COMMON + ["tmp/stage1root/etc/portage/package.use=a",
        "tmp/stage1root/etc/portage/package.mask=b", "tmp/stage1root/etc/portage/make.conf=CHOST=\"z\"",
        "tmp/stage1root/var/tmp/q=1", "tmp/stage1root/etc/hosts=n"]),
    "keep-repos": dict(target="stage3", before=COMMON, extra="keep_repos: mine"),
    "sticky": dict(target="stage3", before=COMMON, conf='options = ["sticky-config"]\n',
        extra="portage_prefix: zz"),
    "prefix": dict(target="stage3", before=COMMON, extra="portage_prefix: zz"),
    "no-interpreter-copy": dict(target="stage3", before=[b for b in COMMON if "sh.catalyst" not in b],
        extra="interpreter: /bin/sh"),
}
MODES = ["lbzip2", "bzip2", "xz", "pixz", "gzip", "lzip", "lzma", "lzop", "tar"]

def repo_name(p):
    return "gentoo"
sb.get_repo_name = repo_name
os.getuid = lambda: 0
real_cmd = sb.cmd
def cmd_no_chown(args, **kw):
    # this host may have no portage user; the call is part of what is recorded
    if args and args[0] == "chown":
        print("chown", args[1:])
        return
    return real_cmd(args, **kw)
sb.cmd = cmd_no_chown
m.namespace = lambda **k: contextlib.nullcontext()

def make_tree(root, lines):
    for ln in lines:
        path, _, data = ln.partition("=")
        full = os.path.join(root, path)
        os.makedirs(os.path.dirname(full), exist_ok=True)
        with open(full, "w") as f:
            f.write(data)

def listing(root):
    out = []
    for d, ds, fs in os.walk(root):
        for x in sorted(ds):
            p = os.path.join(d, x)
            out.append(os.path.relpath(p, root) + "/")
        for x in sorted(fs):
            p = os.path.join(d, x)
            text = open(p).read()
            if text.startswith("# These settings were set by the catalyst"):
                text = "<expected.make.conf>"
            out.append(os.path.relpath(p, root) + "=" + text)
    return sorted(out)

def run_case(name, c):
    d = f"{S}/{name}"
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(f"{d}/share/arch"); os.makedirs(f"{d}/store/snapshots"); os.makedirs(f"{d}/store/builds/default")
    open(f"{d}/share/arch/amd64.toml", "w").write(ARCH)
    open(f"{d}/store/snapshots/gentoo-abc123.sqfs", "w").write("x")
    open(f"{d}/store/builds/default/stage3-amd64-1.tar.xz", "w").write("x")
    conf = c.get("conf", 'options = []\n')
    open(f"{d}/c.conf", "w").write(f'storedir = "{d}/store"\nsharedir = "{d}/share"\n{conf}')
    spec = f"target: {c['target']}\n{BASE}{c.get('extra', '')}"
    open(f"{d}/t.spec", "w").write(spec)
    result = {}
    def go(self):
        chroot = str(self.settings["chroot_path"])
        make_tree(chroot, c["before"])
        self.repos.append(("x", "mine", "x"))
        self.clean()
        result["tree"] = "\n".join(listing(chroot)) + "\n"
        mk = f"{chroot}/etc/portage/make.conf"
        if os.path.exists(mk):
            result["make.conf"] = open(mk).read()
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
    open(f"{out}/arch.toml", "w").write(ARCH)
    open(f"{out}/before", "w").write("\n".join(c["before"]) + "\n")
    for k, v in result.items():
        open(f"{out}/expected.{k}", "w").write(v)
    print(name, sorted(result))

def capture_commands():
    """The shell command line the real compressor runs for every mode."""
    import DeComp.compress as dc
    seen = {}
    real = dc.subcmd
    def fake(args, ident, env=None):
        seen["cmd"] = args
        return True
    lines = []
    for mode in MODES:
        dc.subcmd = fake
        from DeComp.compress import CompressMap
        from DeComp.definitions import COMPRESS_DEFINITIONS, XATTRS_OPTIONS
        import copy
        cm = CompressMap(copy.deepcopy(COMPRESS_DEFINITIONS), env={}, default_mode=mode, comp_prog="-I")
        info = cm.create_infodict(source=".", basedir="/B", filename="/T/name", mode=mode,
                                  auto_extension=True, arch=None, other_options=XATTRS_OPTIONS["linux"])
        cm.compress(info)
        lines.append(f"{mode}\t{seen['cmd']}")
    dc.subcmd = real
    os.makedirs(OUT, exist_ok=True)
    open(f"{OUT}/capture-commands", "w").write("\n".join(lines) + "\n")
    print("capture-commands", len(lines))

for n, c in CASES.items():
    sys.stdout.flush()
    if os.fork() == 0:
        run_case(n, c)
        os._exit(0)
    os.wait()
capture_commands()
