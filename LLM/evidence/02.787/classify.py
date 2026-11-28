"""Classify every requester of dev-lang/python slot 3.15 in the t787 trace.

usage: classify.py PLAN.json TRACE.txt  (prints requester classes and counts)
A requester is `plain` if any occurrence of the atom text is outside every
|| group and every false USE conditional, else `or` if any occurrence is
inside a || group (and no false conditional), else `off`.
"""
import json, os, re, sys

def parse(text):
    toks = text.split()
    pos = 0
    def group(stack_end):
        nonlocal pos
        items = []
        while pos < len(toks):
            t = toks[pos]
            if t == ")":
                pos += 1
                return items
            if t == "(":
                pos += 1
                items.append(("grp", "", group(None)))
            elif t.endswith("?") or t == "||":
                pos += 1
                assert toks[pos] == "(", (t, toks[pos])
                pos += 1
                items.append(("grp", t, group(None)))
            else:
                pos += 1
                items.append(("atom", t, None))
        return items
    return group(None)

def occurrences(items, atom, path, out):
    for kind, t, sub in items:
        if kind == "atom":
            if t == atom:
                out.append(path)
        else:
            occurrences(sub, atom, path + [t], out)

def classify_occ(path, use):
    for g in path:
        if g.endswith("?"):
            flag = g[:-1]
            neg = flag.startswith("!")
            flag = flag.lstrip("!")
            on = flag in use
            if (not on) if not neg else on:
                return "off"
    return "or" if "||" in path else "plain"

def deps_of(cpv, entries):
    cat, pf = cpv.split("/")
    for e in entries:
        if e["category"] == cat and f'{e["package"]}-{e["version"]}' == pf:
            return " ".join(e["dependencies"].values()), set(e["use"]), "plan"
    for repo in sorted(os.listdir("/var/db/repos")):
        p = f"/var/db/repos/{repo}/metadata/md5-cache/{cat}/{pf}"
        if os.path.exists(p):
            kv = dict(l.rstrip("\n").split("=", 1) for l in open(p) if "=" in l)
            d = " ".join(kv.get(k, "") for k in ("DEPEND", "RDEPEND", "BDEPEND", "PDEPEND", "IDEPEND"))
            u = set(open(f"/var/db/pkg/{cpv}/USE").read().split()) if os.path.exists(f"/var/db/pkg/{cpv}/USE") else set()
            return d, u, "md5-cache+vdb"
    return None, None, "missing"

def main(plan, trace):
    entries = json.load(open(plan))["entries"]
    res, counts = {}, {"or": 0, "plain": 0, "off": 0, "unmatched": 0}
    for line in open(trace):
        m = re.match(r"t787 dev-lang/python:3\.15 (\S+) <- (.*)", line)
        if not m:
            continue
        atom, who = m.group(1), m.group(2).split()
        for cpv in who:
            deps, use, src = deps_of(cpv, entries)
            if deps is None:
                res[cpv] = ("unmatched", src); continue
            occ = []
            occurrences(parse(deps), atom, [], occ)
            classes = [classify_occ(p, use) for p in occ]
            c = "plain" if "plain" in classes else "or" if "or" in classes else "off" if classes else "unmatched"
            res[cpv] = (c, f"{src} occ={classes}")
    for cpv, (c, note) in sorted(res.items()):
        print(f"{c:9} {cpv}  {note}")
        counts[c] += 1
    print("COUNTS", " ".join(f"{k}={v}" for k, v in counts.items()))
main(*sys.argv[1:3])
