#!/usr/bin/env python3
"""Give one task to three local models, let them improve on each other, then vote.

Round 1: each model does the task alone. Round 2: each one reads the other two
patches and improves its own. Round 3: each one scores the three patches, without
names, and says which to keep. See README.md.

A patch made elsewhere can be added and put to a new vote with the others.

Usage: council.py run NAME (--task COMMIT | --prompt FILE [--base REV])
       council.py add NAME WHO --tree DIR
       council.py vote NAME BALLOT [--with WHO ...]
       council.py report NAME [BALLOT] [--with WHO ...]
"""

import argparse
import contextlib
import difflib
import json
import random
import shutil
import statistics
import subprocess
import sys
import threading
import time
import urllib.request
from pathlib import Path

import bench

CONFIG = bench.HERE / "council.json"
ROOT = bench.WORK / "council"
SCOPE = bench.REPO / "LLM/tools/scope"
CRITERIA = ("concision", "readability", "style", "complexity", "consistency")
# What a patch may contain; anything else a model leaves behind is scratch.
KEPT = ("crates/", "docs/", "LLM/code-notes/", "Cargo.toml", "Cargo.lock")


# ---- server ---------------------------------------------------------------

def healthy(port):
    try:
        with urllib.request.urlopen(f"http://127.0.0.1:{port}/health", timeout=10) as reply:
            return b"ok" in reply.read()
    except OSError:
        return False


class Server:
    """The one model loaded on the GPU. It stays up while the same member is next."""

    def __init__(self, members, logs):
        self.members, self.logs, self.name, self.process = members, logs, None, None

    def use(self, name):
        member = self.members[name]
        bench.BASE_URL = f"http://127.0.0.1:{member['port']}/v1"
        if name == self.name:
            return
        self.stop()
        busy = [m["port"] for m in self.members.values() if healthy(m["port"])]
        if busy:
            sys.exit(f"a server not started here is listening on port {busy[0]}")
        script = str(Path(member["server"]).expanduser())
        self.process = subprocess.Popen(
            ["sh", SCOPE / "scoperun.sh", "council-server", self.logs / f"server-{name}.log",
             "sh", script])
        self.name = name
        deadline = time.time() + 3600
        while not healthy(member["port"]):
            if self.process.poll() is not None or time.time() > deadline:
                sys.exit(f"the server of {name} did not start, see {self.logs}")
            time.sleep(10)

    def stop(self):
        if self.process:
            subprocess.run(["sh", SCOPE / "ocstop.sh", "council-server"])
            self.process.wait()
            self.process = self.name = None
            time.sleep(20)


def guard(server, stop):
    """Cap the GPU memory clock above 98 C; unload the model after four readings at 104 C."""
    hot, capped = 0, False
    while not stop.wait(20):
        sensor = next(Path("/sys/class/drm").glob("card[0-9]/device/hwmon/hwmon*/temp3_input"), None)
        if not sensor:
            return
        degrees = int(sensor.read_text()) / 1000
        if degrees > 98 and not capped:
            device = sensor.parents[2]
            for file, value in (("power_dpm_force_performance_level", "manual"),
                                ("pp_dpm_mclk", "0 1 2")):
                subprocess.run(["sudo", "-n", "tee", device / file], input=value, text=True,
                               capture_output=True, check=True)
            capped = True
            print(f"GPU memory at {degrees:.0f} C: clock capped", flush=True)
        hot = hot + 1 if degrees >= 104 else 0
        if hot == 4:
            # The agent then fails to reach the model and the run ends.
            print(f"GPU memory at {degrees:.0f} C: stopping", flush=True)
            subprocess.run(["sh", SCOPE / "ocstop.sh", "council-server"])


# ---- trees and patches ----------------------------------------------------

def fresh(rev, dest):
    bench.export(rev, dest)
    bench.fetch(dest)
    (dest / "fixtures").unlink(missing_ok=True)
    (dest / "fixtures").symlink_to("/pmtest/fixtures")


def files(tree):
    return {p.relative_to(tree).as_posix(): p for p in tree.rglob("*")
            if p.is_file() and not p.is_symlink()
            and p.relative_to(tree).as_posix().startswith(KEPT)}


def patch(base, tree):
    """(unified diff, touched paths) of a model's tree against the start tree."""
    old, new = files(base), files(tree)
    chunks, touched = [], []
    for path in sorted(old.keys() | new.keys()):
        before, after = (side[path].read_bytes() if path in side else b"" for side in (old, new))
        if before == after and (path in old) == (path in new):
            continue
        lines = [b.decode(errors="replace").splitlines(keepends=True) for b in (before, after)]
        diff = difflib.unified_diff(*lines, f"a/{path}" if path in old else "/dev/null",
                                    f"b/{path}" if path in new else "/dev/null")
        chunks += [l if l.endswith("\n") else l + "\n\\ No newline at end of file\n" for l in diff]
        touched.append(path)
    return "".join(chunks), touched


def cyclomatic(paths):
    return sum((bench.complexity(p) or (0, 0))[0] for p in paths)


def measure(base, tree, home, out):
    """What anyone can check about a patch without knowing the right answer."""
    diff, touched = patch(base, tree)
    (out / "model.diff").write_text(diff)
    crates = sorted({p.split("/")[1] for p in touched if p.startswith("crates/")})
    packages = " ".join(f"-p {c}" for c in crates)
    for source in tree.glob("crates/**/*.rs"):
        source.touch()
    script = "cargo build -p portuale" + (f" && cargo test --no-run {packages}" if packages else "")
    built = bench.sandbox(tree, home, ["sh", "-c", script], net=False, timeout=1800,
                          log=out / "build.log") == 0
    lines = diff.splitlines()
    rust = [p for p in touched if p.endswith(".rs")]
    facts = {
        "built": built and bool(touched),
        "lines_added": sum(l.startswith("+") and not l.startswith("+++") for l in lines),
        "lines_removed": sum(l.startswith("-") and not l.startswith("---") for l in lines),
        "cyclomatic_added": cyclomatic(tree / p for p in rust if (tree / p).exists())
        - cyclomatic(base / p for p in rust if (base / p).exists()),
        "touched": touched,
    }
    return facts | (bench.lint(tree, home, out, touched) if built else {})


def describe(facts):
    keys = ("built", "lines_added", "lines_removed", "cyclomatic_added",
            "clippy_warnings", "clippy_errors", "fmt_diffs")
    return ", ".join(f"{k}={facts.get(k)}" for k in keys)


# ---- rounds ---------------------------------------------------------------

def agent(tree, home, member, out, prompt, timeout, resume=False):
    config = home / ".config/opencode"
    config.mkdir(parents=True, exist_ok=True)
    (config / "opencode.json").write_text(json.dumps(bench.opencode_config(member), indent=1))
    # The target directory is shared: drop the symbols of the other members' builds.
    crates = " ".join(f"-p {c.name}" for c in sorted((tree / "crates").iterdir()))
    bench.sandbox(tree, home, ["sh", "-c", f"cargo clean {crates}; cargo clean --release {crates}"],
                  net=False, timeout=600, log=out / "clean.log")
    command = ["opencode", "run", "--standalone", "--auto", "--format", "json"]
    command += ["--continue"] if resume else []
    log = out / ("retry.jsonl" if resume else "agent.jsonl")
    return bench.sandbox(tree, home, [*command, prompt], net=True, timeout=timeout, log=log)


def candidate(run, name):
    """An added patch as it is; else the member's revised patch, or the first one if
    the revision broke the build."""
    added = run / f"x-{name}"
    if added.exists():
        facts = json.loads((added / "result.json").read_text())
        return facts | {"round": "added", "diff": added / "model.diff"}
    first, second = (json.loads((run / f"{r}-{name}/result.json").read_text()) for r in ("r1", "r2"))
    round_, facts = ("r1", first) if first["built"] and not second["built"] else ("r2", second)
    return facts | {"round": round_, "diff": run / f"{round_}-{name}/model.diff"}


def revision_prompt(task, peers):
    listed = "\n".join(f"- .council/colleague-{i}.diff: {describe(f)}"
                       for i, f in enumerate(peers, 1))
    return (
        "You implemented the task below in this workspace. Two colleagues did the same task "
        f"on the same start tree, without seeing your work. Their patches:\n{listed}\n\n"
        "Read them. Where one of them does something better than you, change your code to do "
        "it that way. Judge, in this order: does it do everything the task asks; concision; "
        "readability; style; cyclomatic complexity; consistency with the rest of Portuale "
        "(reuse of existing helpers and types, AGENTS.md). Do not take over what is not better. "
        "Leave your code as it is if nothing is. Do not edit anything under .council and do not "
        f"commit. The build must keep working.\n\n--- the task ---\n{task}"
    )


def vote_prompt(task, labelled):
    listed = "\n".join(f"- .council/{label}.diff: {describe(f)}" for label, f in labelled.items())
    scores = ", ".join(f'"{c}": 0' for c in CRITERIA)
    entry = f'{{"complete": true, "follows_instructions": true, {scores}, "why": "one sentence"}}'
    answer = ", ".join(f'"{label}": {entry}' for label in labelled)
    return (
        f"{len(labelled)} patches implement the task below on the Rust workspace you are in, which is "
        f"still unchanged:\n{listed}\n\n"
        "Read all of them and the code around what they change. Do not change any source file. "
        "For each patch answer two separate questions. complete: does the program now behave "
        "as the task asks, in every case it names? Judge only behaviour: a patch that adds a "
        "test, renames something or ignores a rule of the task can still be complete. "
        "follows_instructions: does it respect what the task says to do and not to do? "
        "Then score from 0 (bad) to 4 (very good): concision; readability; style; complexity (low "
        "cyclomatic complexity, simple control flow); consistency with the rest of Portuale. "
        "Then say which one the project should keep.\n\n"
        "Write your answer to the file .council/vote.json, as JSON and nothing else:\n"
        f'{{{answer}, "keep": "A"}}'
        f"\n\n--- the task ---\n{task}"
    )


def read_vote(path, labels):
    """{member: scores} and the member to keep, or None if the file is not a valid vote."""
    try:
        data = json.loads(path.read_text())
        scores = {name: data[label] for label, name in labels.items()}
        for entry in scores.values():
            if any(not isinstance(entry[q], bool)
                   for q in ("complete", "follows_instructions")) or \
                    any(entry[c] not in range(5) for c in CRITERIA):
                return None
        return {"scores": scores, "keep": labels[data["keep"]]}
    except (OSError, ValueError, KeyError, TypeError):
        return None


def step(run, kind, name, names, task, member, timeout, ballot="", extras=()):
    out = run / f"{kind}{ballot}-{name}"
    shutil.rmtree(out, ignore_errors=True)
    out.mkdir()
    # A new ballot gets a new home, so the voter cannot read its earlier answer.
    tree, base, home = out / "tree", run / "base", run / f"home{ballot}-{name}"
    began = time.time()
    if kind == "r1":
        fresh(task["rev"], tree)
        code = agent(tree, home, member, out, task["prompt"], timeout)
    elif kind == "r2":
        shutil.copytree(run / f"r1-{name}/tree", tree, symlinks=True)
        (tree / ".council").mkdir(exist_ok=True)
        others = [n for n in names if n != name]
        random.Random(f"{run.name}{name}").shuffle(others)
        peers = []
        for i, other in enumerate(others, 1):
            shutil.copyfile(run / f"r1-{other}/model.diff", tree / f".council/colleague-{i}.diff")
            peers.append(json.loads((run / f"r1-{other}/result.json").read_text()))
        code = agent(tree, home, member, out, revision_prompt(task["prompt"], peers), timeout)
    else:
        fresh(task["rev"], tree)
        (tree / ".council").mkdir()
        # Each voter gets its own order, so position favours nobody.
        entries = [*names, *extras]
        order = random.Random(f"{run.name}vote{name}").sample(entries, len(entries))
        labels = dict(zip("ABCDEFGH", order))
        labelled = {}
        for label, other in labels.items():
            labelled[label] = candidate(run, other)
            shutil.copyfile(labelled[label]["diff"], tree / f".council/{label}.diff")
        answer = tree / ".council/vote.json"
        code = agent(tree, home, member, out, vote_prompt(task["prompt"], labelled), timeout)
        if not read_vote(answer, labels):
            code = agent(tree, home, member, out,
                         "Write .council/vote.json now, as valid JSON in the form asked.",
                         timeout, resume=True)
    if kind == "r3":
        result = {"vote": read_vote(tree / ".council/vote.json", labels), "labels": labels}
    else:
        result = measure(base, tree, home, out)
        if task["hidden"]:
            (out / "hidden").mkdir()
            graded = bench.grade(task["hidden"], tree, home, out / "hidden")
            # For the report only: no model ever sees it.
            result["hidden_tests_passed"] = graded["passed"]
            result["hidden_tests_adapted"] = graded["adapted_tests"]
    result |= {"exit": code, "seconds": round(time.time() - began)}
    (out / "result.json").write_text(json.dumps(result, indent=1))
    print(f"{kind} {name}: exit={code} {result['seconds']}s", flush=True)


# ---- result ---------------------------------------------------------------

def tally(candidates, votes):
    """Rank the patches: one that builds and is complete, then two keep votes, then
    the mean score the other voters gave it. Own scores do not count."""
    rows = {}
    for name, facts in candidates.items():
        others = [v["scores"][name] for voter, v in votes.items() if voter != name]
        keeps = [voter for voter, v in votes.items() if v["keep"] == name]
        rows[name] = facts | {
            # At least half of the others.
            "complete": sum(s["complete"] for s in others) * 2 >= len(others),
            "follows": f"{sum(s.get('follows_instructions', False) for s in others)}/{len(others)}",
            "score": statistics.mean(sum(s[c] for c in CRITERIA) for s in others) if others else 0,
            "self_score": sum(votes[name]["scores"][name][c] for c in CRITERIA)
            if name in votes else None,
            "keeps": keeps,
        }

    def key(name):
        row = rows[name]
        return (row["built"], row["complete"], len(row["keeps"]) >= 2, row["score"],
                len([v for v in row["keeps"] if v != name]),
                -row["cyclomatic_added"], -row["lines_added"])

    return [(name, rows[name]) for name in sorted(rows, key=key, reverse=True)]


def write_report(run, names, ballot="", extras=()):
    candidates = {n: candidate(run, n) for n in (*names, *extras)}
    votes = {}
    for name in names:
        vote = json.loads((run / f"r3{ballot}-{name}/result.json").read_text())["vote"]
        if vote:
            votes[name] = vote
    ranking = tally(candidates, votes)
    winner, row = ranking[0]
    shutil.copyfile(row["diff"], run / f"winner{ballot}.diff")
    text = [f"# Council {run.name}{ballot}", "", f"Keep: **{winner}** ({row['round']})"
            + ("" if row["built"] else " — it does not build, nothing is good enough"), "",
            f"Valid votes: {len(votes)} of {len(names)}.", "",
            "| Who | Score /20 | Own score | Keep votes | Complete | Follows instructions | "
            "Built | +/- | Cyclomatic | Hidden tests r1, r2 |",
            "|---|---|---|---|---|---|---|---|---|---|"]
    for name, r in ranking:
        steps = [f"x-{name}"] if name in extras else [f"r1-{name}", f"r2-{name}"]
        hidden = []
        for s in steps:
            facts = json.loads((run / s / "result.json").read_text())
            ok = facts.get("hidden_tests_passed")
            hidden.append(ok and facts.get("hidden_tests_adapted") and "adapted" or ok)
        hidden = "—" if set(hidden) == {None} else ", ".join(
            "passed, own tests" if h == "adapted" else "passed" if h else "failed" for h in hidden)
        text.append(f"| {name} | {r['score']:.1f} | {r['self_score']} | {', '.join(r['keeps']) or '—'} | "
                    f"{r['complete']} | {r['follows']} | {r['built']} | +{r['lines_added']} -{r['lines_removed']} | "
                    f"{r['cyclomatic_added']:+.0f} | {hidden} |")
    text.append("")
    for voter, vote in votes.items():
        text += [f"## What {voter} said", ""]
        text += [f"- {n}: {s.get('why', '')}" for n, s in vote["scores"].items()]
        text.append("")
    (run / f"report{ballot}.md").write_text("\n".join(text))
    print("\n".join(text))


# ---- commands -------------------------------------------------------------

@contextlib.contextmanager
def serving(config, logs):
    """A server for the steps inside, watched by the thermal guard and stopped after."""
    server, stop = Server(config["members"], logs), threading.Event()
    if config.get("thermal_guard"):
        threading.Thread(target=guard, args=(server, stop), daemon=True).start()
    try:
        yield server
    finally:
        stop.set()
        server.stop()


def load_task(args):
    """{rev: start commit, prompt: text, hidden: the bench task or None}."""
    if args.task:
        tasks = json.loads(Path(args.tasks).read_text())
        found = next((t for t in tasks if t["commit"] == args.task), None)
        if not found:
            sys.exit(f"{args.task} is not in {args.tasks}")
        prompts = "porting-prompts" if found.get("prompt") else None
        return {"rev": bench.git("rev-parse", f"{args.task}^").strip(),
                "prompt": bench.hard_prompt(found, prompts=prompts), "hidden": found}
    prompt = (Path(args.prompt).read_text().strip() +
              "\n\nFollow AGENTS.md. Do not commit. Build your change and run only the tests "
              "that concern it, under `timeout 600`: some of the full suite hangs in this "
              "sandbox.\n")
    return {"rev": bench.git("rev-parse", args.base).strip(), "prompt": prompt, "hidden": None}


def run(args):
    config = json.loads(CONFIG.read_text())
    members = config["members"]
    names = list(members)
    out = ROOT / args.name
    out.mkdir(parents=True, exist_ok=True)
    saved = out / "task.json"
    if args.task or args.prompt:
        task = load_task(args)
        if saved.exists() and json.loads(saved.read_text()) != task:
            sys.exit(f"{out} holds another task, choose a new name")
        saved.write_text(json.dumps(task, indent=1))
    elif saved.exists():
        task = json.loads(saved.read_text())
    else:
        sys.exit("a new council needs --task or --prompt")
    subprocess.run(["sh", bench.REPO / "LLM/tools/check-work-space.sh"], check=True,
                   stdout=subprocess.DEVNULL)
    bench.TARGET = bench.WORK / "target-council"
    fresh(task["rev"], out / "base")
    # Each round starts with the model the last one left loaded.
    orders = {"r1": names, "r2": names[-1:] + names[:-1], "r3": names[-2:] + names[:-2]}
    with serving(config, out) as server:
        for kind, order in orders.items():
            for name in order:
                if not (out / f"{kind}-{name}/result.json").exists():
                    server.use(name)
                    step(out, kind, name, names, task, members[name],
                         args.vote_timeout if kind == "r3" else args.timeout)
    write_report(out, names)


def add(args):
    """Measure a patch made elsewhere, as the members' patches are measured."""
    run_dir, out = ROOT / args.name, ROOT / args.name / f"x-{args.who}"
    task = json.loads((run_dir / "task.json").read_text())
    shutil.rmtree(out, ignore_errors=True)
    out.mkdir()
    tree, source = out / "tree", Path(args.tree).resolve()
    fresh(task["rev"], tree)
    # Only the files a patch may hold are taken from the other tree.
    for path in patch(run_dir / "base", source)[1]:
        if (source / path).exists():
            (tree / path).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source / path, tree / path)
        else:
            (tree / path).unlink()
    bench.TARGET = bench.WORK / "target-council"
    home = run_dir / f"home-{args.who}"
    facts = measure(run_dir / "base", tree, home, out)
    if task["hidden"]:
        (out / "hidden").mkdir()
        graded = bench.grade(task["hidden"], tree, home, out / "hidden")
        facts["hidden_tests_passed"] = graded["passed"]
        facts["hidden_tests_adapted"] = graded["adapted_tests"]
    (out / "result.json").write_text(json.dumps(facts, indent=1))
    print(json.dumps(facts))


def vote(args):
    """Vote again, apart from the first ballot, with any added patches too."""
    config = json.loads(CONFIG.read_text())
    members, names = config["members"], list(config["members"])
    out, ballot = ROOT / args.name, f"-{args.ballot}"
    task = json.loads((out / "task.json").read_text())
    bench.TARGET = bench.WORK / "target-council"
    with serving(config, out) as server:
        for name in names:
            if not (out / f"r3{ballot}-{name}/result.json").exists():
                server.use(name)
                step(out, "r3", name, names, task, members[name], args.vote_timeout,
                     ballot, args.extras)
    write_report(out, names, ballot, args.extras)


def report(args):
    names = list(json.loads(CONFIG.read_text())["members"])
    write_report(ROOT / args.name, names, f"-{args.ballot}" if args.ballot else "", args.extras)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(required=True)
    p = sub.add_parser("run", help="start a council, or go on with one that stopped")
    p.add_argument("name")
    what = p.add_mutually_exclusive_group()
    what.add_argument("--task", help="commit of a validated bench task")
    what.add_argument("--prompt", help="file that describes a new task")
    p.add_argument("--tasks", default=str(bench.VALIDATED), help="validated list that holds --task")
    p.add_argument("--base", default="HEAD", help="start commit for --prompt")
    p.add_argument("--timeout", type=int, default=7200, help="seconds for each model in rounds 1 and 2")
    p.add_argument("--vote-timeout", type=int, default=3600)
    p.set_defaults(func=run)
    p = sub.add_parser("add", help="add a patch made elsewhere")
    p.add_argument("name")
    p.add_argument("who")
    p.add_argument("--tree", required=True, help="the start tree with the patch applied")
    p.set_defaults(func=add)
    p = sub.add_parser("vote", help="a new ballot on the finished patches")
    p.add_argument("name")
    p.add_argument("ballot")
    p.add_argument("--with", dest="extras", nargs="*", default=[], help="added patches")
    p.add_argument("--vote-timeout", type=int, default=3600)
    p.set_defaults(func=vote)
    p = sub.add_parser("report")
    p.add_argument("name")
    p.add_argument("ballot", nargs="?")
    p.add_argument("--with", dest="extras", nargs="*", default=[])
    p.set_defaults(func=report)
    args = parser.parse_args()
    args.func(args)


if __name__ == "__main__":
    sys.exit(main())
