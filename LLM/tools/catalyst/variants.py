#!/usr/bin/env python3
"""Differential check of `sestante catalyst` against the real catalyst 4.2.0, no root needed.

Run in a scratch directory holding c.conf (storedir/distdir under it, `options = []`), a
seed file store/builds/default/stage2-amd64-1.tar.xz, store/snapshots/gentoo-stable.sqfs and
a confdir/ directory; drive.py is copied there. SESTANTE=path/to/sestante python3 variants.py.
A snapshot target that is really run clones from the network: drive.py patches run().
"""
import subprocess, re, os
GOOD=dict(subarch="amd64",target="stage3",version_stamp="1",snapshot_treeish="stable",rel_type="default",profile="default/linux/amd64/23.0",source_subpath="default/stage2-amd64-1")
def spec(d): return "".join(f"{k}: {v}\n" for k,v in d.items())
V={}
V["good"]=GOOD
for k in GOOD:
    d=dict(GOOD); del d[k]; V["missing-"+k]=d
V["unknown-key"]={**GOOD,"bogus":"1"}
V["old-version"]={**{k:v for k,v in GOOD.items() if k!="version_stamp"},"version":"1"}
V["target-netboot2"]={**GOOD,"target":"netboot2"}
V["target-stage4-nopkgs"]={**GOOD,"target":"stage4"}
V["target-stage4"]={**GOOD,"target":"stage4","stage4/packages":"app-editors/vim"}
V["livecd2-nokernel"]={**GOOD,"target":"livecd-stage2"}
V["livecd2-kernel"]={**GOOD,"target":"livecd-stage2","boot/kernel":"gentoo","boot/kernel/gentoo/sources":"gentoo-sources"}
V["kernel-undeclared"]={**GOOD,"target":"livecd-stage2","boot/kernel":"gentoo","boot/kernel/other/sources":"x"}
V["bad-subarch"]={**GOOD,"subarch":"nosuch"}
V["subarch-k8"]={**GOOD,"subarch":"k8"}
V["confdir-missing"]={**GOOD,"portage_confdir":"/nowhere"}
V["confdir-ok"]={**GOOD,"portage_confdir":os.getcwd()+"/confdir"}
V["snapshot"]={"target":"snapshot","snapshot_treeish":"stable"}
V["snapshot-extra"]={"target":"snapshot","version_stamp":"1"}
V["diskimage1"]={**GOOD,"target":"diskimage-stage1","diskimage/packages":"x"}
V["embedded"]={**GOOD,"target":"embedded"}
V["none-value"]={**GOOD,"cflags":"none"}
V["empty-required"]={**GOOD,"profile":""}
V["netboot-pkg"]={**GOOD,"target":"netboot","boot/kernel":"gentoo","netboot/packages":"foo","netboot/packages/foo/files":"/x"}
for name,d in V.items():
    open(f"v-{name}.spec","w").write(spec(d))
    real=subprocess.run(["python3","drive.py",f"v-{name}.spec"],capture_output=True,text=True)
    txt=real.stdout+real.stderr
    errs=re.findall(r"CatalystError: (.*)",txt)
    # accepted = the run got as far as the seed
    r_acc= "CONSTRUCTED" in txt
    mine=subprocess.run([os.environ.get("SESTANTE","sestante"),"catalyst","-c","c.conf","-f",f"v-{name}.spec"],capture_output=True,text=True)
    m_acc= mine.returncode==0
    flag="" if r_acc==m_acc else "   <<<<<< DIFF"
    print(f"{name:24} real={'accept' if r_acc else 'reject'} mine={'accept' if m_acc else 'reject'}{flag}")
    if flag: print("   real:",errs[:3]); print("   mine:",mine.stdout.strip().splitlines()[:3])
