#!/usr/bin/env python3
"""Differential check of `sestante catalyst --prepare` against catalyst 4.2.0's prepare_sequence.

Usage: SESTANTE=path/to/sestante compare_prepare.py SCRATCH_DIR
Builds a fake seed and a snapshot (real tar and tar2sqfs), runs the four real prepare steps
(unpack, config_profile_link, setup_confdir, process_repos) without root and without mounts,
runs ours on a second storedir, and compares the two chroots (type, mode, link target, content).
"""
import contextlib, os, subprocess, sys

S = os.path.abspath(sys.argv[1])
SESTANTE = os.environ.get("SESTANTE", "sestante")
os.makedirs(S, exist_ok=True)

def sh(*a, **k):
    return subprocess.run(a, check=True, capture_output=True, text=True, **k)

def build_store(name, snap_repo="gentoo"):
    store = f"{S}/{name}/store"
    for d in ("builds/default", "snapshots"):
        os.makedirs(f"{store}/{d}", exist_ok=True)
    src = f"{S}/{name}/seed-src"
    for d in ("etc/portage", "usr/bin", "var/db/repos"):
        os.makedirs(f"{src}/{d}", exist_ok=True)
    open(f"{src}/etc/portage/make.conf", "w").write("OLD=1\n")
    open(f"{src}/usr/bin/marker", "w").write("one")
    sh("tar", "-cJf", f"{store}/builds/default/stage3-amd64-1.tar.xz", "-C", src, ".")
    snap = f"{S}/{name}/snap-src/profiles"
    os.makedirs(snap, exist_ok=True)
    open(f"{snap}/repo_name", "w").write(snap_repo + "\n")
    tar = subprocess.run(["tar", "-cf", "-", "profiles"], cwd=f"{S}/{name}/snap-src", capture_output=True, check=True).stdout
    subprocess.run(["tar2sqfs", f"{store}/snapshots/gentoo-abc123.sqfs", "-q", "-f"], input=tar, check=True)
    conf = f"{S}/{name}/catalyst.conf"
    open(conf, "w").write(f'storedir = "{store}"\ndistdir = "{S}"\noptions = []\n')
    return store, conf

def spec(name, extra):
    path = f"{S}/{name}/t.spec"
    open(path, "w").write("subarch: amd64\ntarget: stage1\nversion_stamp: 1\nrel_type: default\n"
                          "profile: default/linux/amd64/23.0\nsnapshot_treeish: abc123\n"
                          "source_subpath: default/stage3-amd64-1\n" + extra)
    return path

def tree(root):
    out = {}
    for dp, dns, fns in os.walk(root):
        for n in dns + fns:
            p = os.path.join(dp, n)
            st = os.lstat(p)
            rel = os.path.relpath(p, root)
            if os.path.islink(p):
                out[rel] = ("link", os.readlink(p))
            elif os.path.isdir(p):
                out[rel] = ("dir", oct(st.st_mode & 0o7777))
            else:
                out[rel] = ("file", oct(st.st_mode & 0o7777), open(p, "rb").read())
    return out

def real(name, conf, specfile):
    sys.path.insert(0, "/usr/lib/python3.14/site-packages")
    import catalyst.main as m
    import catalyst.base.stagebase as sb
    from catalyst.base.stagebase import StageBase
    def repo_name(p):
        p = str(p)
        if p.endswith(".sqfs"):
            return subprocess.run(["unsquashfs", "-cat", p, "profiles/repo_name"], capture_output=True, text=True).stdout.strip()
        return open(os.path.join(p, "profiles/repo_name")).read().strip()
    sb.get_repo_name = repo_name
    StageBase.run = lambda self: (self.prepare_only(), True)[1]
    def prepare_only(self):
        for step in self.prepare_sequence:
            step()
    StageBase.prepare_only = prepare_only
    os.getuid = lambda: 0
    m.namespace = lambda **k: contextlib.nullcontext()
    try:
        m.main(["-c", conf, "-f", specfile])
    except SystemExit:
        pass

def scenario(name, extra, snap_repo="gentoo", prep=None):
    results = {}
    for who in ("real", "ours"):
        store, conf = build_store(f"{name}-{who}", snap_repo)
        sf = spec(f"{name}-{who}", extra.replace("@S", f"{S}/{name}-{who}"))
        if prep:
            prep(f"{S}/{name}-{who}")
        if who == "real":
            sys.stdout.flush()
            pid = os.fork()
            if pid == 0:
                real(name, conf, sf)
                os._exit(0)
            os.waitpid(pid, 0)
        else:
            r = subprocess.run([SESTANTE, "catalyst", "-c", conf, "-f", sf, "--prepare", "--no-root-check"], capture_output=True, text=True)
            if r.returncode:
                print(name, "OURS FAILED:", r.stdout, r.stderr)
        results[who] = tree(f"{store}/tmp/default/stage1-amd64-1")
    a, b = results["real"], results["ours"]
    # Known upstream bug: catalyst passes mode=1777 (decimal) for chroot/tmp, which is 0o3361;
    # sestante makes it 0o1777, as intended. Everything else must be identical.
    if a.get("tmp") == ("dir", "0o3361") and b.get("tmp") == ("dir", "0o1777"):
        a["tmp"] = b["tmp"]
    diffs = [k for k in sorted(set(a) | set(b)) if a.get(k) != b.get(k)]
    print(f"{name:14} entries={len(a):3} {'SAME' if not diffs else 'DIFF ' + str(diffs[:6])}")
    return not diffs

def confdir(d):
    os.makedirs(f"{d}/confdir/package.use", exist_ok=True)
    open(f"{d}/confdir/make.conf", "w").write('CFLAGS="-O2"\n')
    open(f"{d}/confdir/package.use/x", "w").write("a/b foo\n")

def overlay(d):
    os.makedirs(f"{d}/ovl/profiles", exist_ok=True)
    open(f"{d}/ovl/profiles/repo_name", "w").write("myovl\n")

ok = [
    scenario("plain", ""),
    scenario("confdir", "portage_confdir: @S/confdir\n", prep=confdir),
    scenario("overlay", "repos: @S/ovl\n", prep=overlay),
    scenario("othermain", "", snap_repo="other"),
]
sys.exit(0 if all(ok) else 1)
