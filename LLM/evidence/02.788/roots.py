import os, subprocess, sys, tempfile, pathlib
PM = pathlib.Path(__file__).resolve().parents[3] / "../pmtest"
sys.path.insert(0, str(PM / "pytests-contract-suite"))
import health_checker as hc
FX = PM / "fixtures"
SHAPES = [
    ("w772a", ["dev-libs/w772aone", "dev-libs/w772atwo"], {"dev-libs/w772aone-1": "0", "dev-libs/w772atwo-1": "0"}),
    ("w772b", ["dev-libs/w772bone", "dev-libs/w772btwo"], {}),
    ("w772c", ["dev-libs/w772cuser", "dev-libs/w772cslot"], {"dev-libs/w772cuser-1": "0", "dev-libs/w772cslot-1": "1"}),
    ("w772d", ["dev-libs/w772duser", "dev-libs/w772dprov"], {"dev-libs/w772duser-1": "0", "dev-libs/w772dprov-1": "0/1"}),
    ("w772e", ["dev-libs/w772euser", "dev-libs/w772eprov"], {"dev-libs/w772euser-1": "0", "dev-libs/w772eprov-1": "0/1"}),
    ("w764a", ["dev-libs/w764ab"], {}), ("w764c", ["dev-libs/w764cb"], {}), ("w764d", ["dev-libs/w764db"], {}),
]
for name, world, installed in SHAPES:
    with tempfile.TemporaryDirectory(dir="/var/tmp/788") as t:
        root = pathlib.Path(t) / "root"
        (root / "var/lib/portage").mkdir(parents=True)
        (root / "var/lib/portage/world").write_text("".join(w + "\n" for w in world))
        (root / "var/db/pkg").mkdir(parents=True)
        for cpv, slot in installed.items():
            e = root / "var/db/pkg" / cpv
            e.mkdir(parents=True)
            for k, v in (("CATEGORY", cpv.split("/")[0]), ("EAPI", "8"), ("SLOT", slot), ("repository", "testrepo")):
                (e / k).write_text(v + "\n")
        env = dict(os.environ, PORTAGE_CONFIGROOT=str(FX), ROOT=str(root),
                   PORTAGE_RUNNING_ROOT=str(root), DISTDIR=str(FX / "distfiles"))
        r = subprocess.run([sys.argv[1], "--plan-world", "--json", "--sort", "depend"],
                           capture_output=True, text=True, env=env, check=False)
        doc = hc.parse_json_output(r.stdout)
        rows = [e["package"] for e in doc["entries"] if e["package"].startswith(name[:4])]
        found = [(f.property, f.package) for f in hc.check_document(doc, root / "var/db/pkg")
                 if f.is_failure and not f.pre_existing]
        lines = [l for l in r.stderr.splitlines() if "build cycle" in l or "before its build dependency" in l]
        print(name, "rc", r.returncode, rows, "found", found)
        for l in lines:
            print("   ", l)
