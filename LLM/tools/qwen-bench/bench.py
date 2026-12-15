#!/usr/bin/env python3
"""Measure how well a local model writes portuale code.

Each task is a real commit: the model gets the parent tree plus the commit's
tests and must make those tests pass. See README.md.

Usage: bench.py mine | validate | check | run VARIANT | rescore | report
"""

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
PMTEST = REPO.parent / "pmtest"
WORK = Path(os.environ.get("PORTUALE_BENCH_WORK", Path.home() / ".cache/portuale-bench"))
TASKS = Path(os.environ.get("PORTUALE_BENCH_TASKS", HERE / "tasks.json"))
# The expected test names are large and rebuilt by `validate`, so stay outside git.
VALIDATED = WORK / "validated.json"
MODEL = "qwen4-35b-a3b-ud-iq4_xs"
BASE_URL = os.environ.get("PORTUALE_BENCH_URL", "http://127.0.0.1:8080/v1")
TEST_FILE = re.compile(r"/tests/|/tests\.rs$|_tests?\.rs$")
TEST_EVENT = re.compile(r'\{ "type": "test", "name": "([^"]+)", "event": "(ok|failed)"')


def git(*args, binary=False):
    out = subprocess.run(["git", "-C", REPO, *args], capture_output=True, check=True).stdout
    return out if binary else out.decode()


# ---- task selection -------------------------------------------------------

def mine(args):
    """List commits that change a little code and bring tests in separate files."""
    log = git("log", "--no-merges", f"--since={args.since}", f"--until={args.until}",
              "--format=%x01%h%x02%s", "--numstat")
    skip = {t["commit"] for f in args.exclude for t in json.loads(Path(f).read_text())}
    found = []
    for record in log.split("\x01")[1:]:
        head, *rows = record.strip().split("\n")
        commit, subject = head.split("\x02")
        src, tests, added, tested = [], [], 0, 0
        for row in filter(None, rows):
            plus, _, path = row.split("\t")
            if not path.startswith("crates/") or not path.endswith(".rs") or plus == "-":
                continue
            if TEST_FILE.search(path):
                tests.append(path)
                tested += int(plus)
            else:
                src.append(path)
                added += int(plus)
        if commit in skip:
            continue
        if tests and src and len(src) <= 3 and 15 <= added <= 150 and tested >= 10:
            found.append({
                "commit": commit,
                "subject": subject,
                "src": src,
                "tests": tests,
                "crates": sorted({p.split("/")[1] for p in src + tests}),
                "added": added,
            })
    # Newest first, taking one crate after another so none dominates.
    queues = {}
    for task in found:
        queues.setdefault(task["crates"][0], []).append(task)
    picked = []
    while len(picked) < args.limit and any(queues.values()):
        for queue in queues.values():
            if queue and len(picked) < args.limit:
                picked.append(queue.pop(0))
    TASKS.write_text(json.dumps(picked, indent=1) + "\n")
    print(f"{len(found)} candidates, {len(picked)} written to {TASKS}")


# ---- trees and sandbox ----------------------------------------------------

def export(commit, dest):
    shutil.rmtree(dest, ignore_errors=True)
    dest.mkdir(parents=True)
    tar = git("archive", commit, binary=True)
    subprocess.run(["tar", "-x", "-C", dest], input=tar, check=True)


def overlay(commit, paths, dest):
    for path in paths:
        target = dest / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(git("show", f"{commit}:{path}", binary=True))


def changed(task, tests):
    """Paths the commit touched under crates/, either its test files or the rest."""
    names = git("diff", "--name-only", f"{task['commit']}^", task["commit"], "--", "crates")
    out = []
    for path in names.split():
        if bool(TEST_FILE.search(path)) == tests and exists(task["commit"], path):
            out.append(path)
    return out


def exists(commit, path):
    probe = subprocess.run(["git", "-C", REPO, "cat-file", "-e", f"{commit}:{path}"],
                           capture_output=True)
    return probe.returncode == 0


def start_tree(task, dest, *, tests=True):
    """The tree the model starts from: parent code and, unless hidden, the commit's tests."""
    export(f"{task['commit']}^", dest)
    fetch(dest)
    if tests:
        overlay(task["commit"], changed(task, tests=True), dest)
    link = dest / "fixtures"
    link.unlink(missing_ok=True)
    link.symlink_to("/pmtest/fixtures")


def fetch(tree):
    """Download the tree's dependencies; the sandbox itself builds offline."""
    subprocess.run(["cargo", "fetch", "--quiet", "--locked",
                    "--manifest-path", tree / "Cargo.toml"],
                   env={**os.environ, "CARGO_HOME": str(WORK / "cargo")}, check=True)


def sandbox(tree, home, cmd, *, net, timeout, log):
    """Run cmd with the tree at /work and nothing else of the user's visible."""
    cargo = WORK / "cargo"
    opencode = Path.home() / ".opencode/bin"
    for path in (home / ".cargo/registry", home / ".cargo/git", WORK / "target", tree):
        path.mkdir(parents=True, exist_ok=True)
    argv = [
        "bwrap", "--die-with-parent", "--unshare-all",
        *(["--share-net"] if net else []),
        "--ro-bind", "/usr", "/usr",
        "--symlink", "usr/bin", "/bin", "--symlink", "usr/sbin", "/sbin",
        "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib64", "/lib64",
        "--ro-bind", "/etc", "/etc",
        "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp", "--tmpfs", "/var/tmp",
        "--bind", str(home), "/home/bench",
        "--ro-bind", str(cargo / "registry"), "/home/bench/.cargo/registry",
        "--ro-bind", str(cargo / "git"), "/home/bench/.cargo/git",
        "--ro-bind", str(opencode), "/opt/opencode",
        "--ro-bind", str(HERE / "shim"), "/opt/shim",
        "--ro-bind", str(PMTEST / "fixtures"), "/pmtest/fixtures",
        "--bind", str(tree), "/work",
        "--bind", str(WORK / "target"), "/target",
        "--clearenv",
        "--setenv", "HOME", "/home/bench",
        "--setenv", "PATH", "/opt/shim:/usr/bin:/usr/sbin:/opt/opencode",
        "--setenv", "LANG", "C.UTF-8",
        "--setenv", "CARGO_TARGET_DIR", "/target",
        "--setenv", "CARGO_PROFILE_DEV_DEBUG", "0",
        "--setenv", "CARGO_PROFILE_TEST_DEBUG", "0",
        "--setenv", "CARGO_NET_OFFLINE", "true",
        # Keep test executables in deps/, where the tests find the built binary.
        "--setenv", "__CARGO_TEMPORARY_BUILD_DIR_NEW_LAYOUT_OPT_OUT", "1",
        "--chdir", "/work", *cmd,
    ]
    with open(log, "wb") as out:
        try:
            return subprocess.run(argv, stdin=subprocess.DEVNULL, stdout=out,
                                  stderr=subprocess.STDOUT, timeout=timeout).returncode
        except subprocess.TimeoutExpired:
            return 124


def run_tests(task, tree, home, log):
    """Return {test name: passed}; an empty dict means the tests did not build."""
    packages = [arg for crate in task["crates"] for arg in ("-p", crate)]
    # Rebuild everything the tree changed: the target dir is shared between trees
    # whose files carry commit times, which cargo would otherwise take as fresh.
    for source in tree.glob("crates/**/*.rs"):
        os.utime(source)
    # Some unit tests spawn the built binary, which `cargo test` does not build.
    # RUSTC_BOOTSTRAP lets a stable libtest report results as JSON.
    script = ('export RUSTC_BOOTSTRAP=1; cargo build -p portuale && '
              'exec cargo test --no-fail-fast "$@" -- -Z unstable-options --format json')
    sandbox(tree, home, ["sh", "-c", script, "sh", *packages],
            net=False, timeout=600, log=log)
    return parse_results(log)


def parse_results(log):
    results, binary = {}, ""
    for line in log.read_text(errors="replace").splitlines():
        if line.lstrip().startswith(("Running ", "Doc-tests ")):
            binary = re.sub(r"-[0-9a-f]{16}\)?$", "", Path(line.split()[-1].lstrip("(")).name)
        # Searched anywhere in the line: child processes write to the same stream.
        for name, event in TEST_EVENT.findall(line):
            results[f"{binary}::{name}"] = event == "ok"
    return results


def hidden_tests(task):
    """Expected tests whose code the model never gets.

    A commit can add a test inside a source file. The start tree does not have
    it, so no answer could make it pass.
    """
    def functions(commit, paths):
        found = set()
        for path in paths:
            if path.endswith(".rs") and exists(commit, path):
                source = git("show", f"{commit}:{path}")
                found.update(re.findall(r"\bfn\s+(\w+)", source))
        return found

    commit = task["commit"]
    sources = changed(task, tests=False)
    added = functions(commit, sources) - functions(f"{commit}^", sources)
    added -= functions(commit, changed(task, tests=True))
    return {n for n in task["must_pass"] if n.split(" - ")[0].rsplit("::", 1)[-1] in added}


# ---- validate -------------------------------------------------------------

def validate(args):
    """Keep the tasks whose tests fail before the commit and pass after it."""
    tasks = json.loads(TASKS.read_text())
    home = WORK / "home-validate"
    kept = []
    for task in tasks:
        base = WORK / "validate" / task["commit"]
        base.mkdir(parents=True, exist_ok=True)
        tree = base / "tree"
        start_tree(task, tree)
        before = run_tests(task, tree, home, base / "before.log")
        export(task["commit"], tree)
        fetch(tree)
        (tree / "fixtures").unlink(missing_ok=True)
        (tree / "fixtures").symlink_to("/pmtest/fixtures")
        after = run_tests(task, tree, home, base / "after.log")
        if "failed to load source for dependency" in (base / "after.log").read_text():
            sys.exit(f"{task['commit']}: the sandbox lacks a dependency, see {base}")
        # A second run weeds out flaky tests, which would fail good answers.
        again = run_tests(task, tree, home, base / "again.log")
        after = {n: ok and again.get(n, False) for n, ok in after.items()}
        must_pass = sorted(n for n, ok in after.items() if ok and not before.get(n, False))
        must_keep = sorted(n for n, ok in after.items() if ok and before.get(n, False))
        shutil.rmtree(tree)
        hidden = hidden_tests({**task, "must_pass": must_pass})
        must_pass = [n for n in must_pass if n not in hidden]
        verdict = "keep" if must_pass else "drop"
        print(f"{task['commit']} {verdict} flip={len(must_pass)} {task['subject']}", flush=True)
        if must_pass:
            kept.append({**task, "must_pass": must_pass, "must_keep": must_keep})
            # Written after each task, so an interrupted run keeps its work.
            VALIDATED.write_text(json.dumps(kept, indent=1))
        if len(kept) == args.want:
            break
    listed = [{k: v for k, v in t.items() if not k.startswith("must_")} for t in kept]
    TASKS.write_text(json.dumps(listed, indent=1) + "\n")
    print(f"{len(kept)} usable tasks")


def check(args):
    """Grade each commit's own sources as if a model had written them."""
    tasks = json.loads(VALIDATED.read_text())
    home = WORK / "home-validate"
    bad = 0
    for task in tasks:
        if args.only and task["commit"] not in args.only:
            continue
        out = WORK / "check" / task["commit"]
        tree = out / "tree"
        export(task["commit"], tree)
        verdict = grade(task, tree, home, out)
        shutil.rmtree(tree)
        bad += not verdict["passed"]
        state = "ok" if verdict["passed"] else "BAD"
        print(f"{task['commit']} {state} failed={verdict['failed']} broken={verdict['broken']}", flush=True)
    print(f"check done, {bad} tasks reject their own solution")
    if bad:
        sys.exit(1)


# ---- run ------------------------------------------------------------------

def opencode_config(variant):
    effort = variant.get("effort", "high")
    context = variant.get("context", 131072)
    return {
        "$schema": "https://opencode.ai/config.json",
        "model": f"strata/{MODEL}",
        "share": "disabled",
        "autoupdate": False,
        "compaction": {"auto": True, "buffer": 16000},
        "providers": {"strata": {
            "package": "@opencode/ai/providers/openai-compatible",
            "name": "Strata (local)",
            "settings": {"baseURL": BASE_URL, "apiKey": "strata-local"},
            "models": {MODEL: {
                "name": MODEL,
                "type": "chat",
                "capabilities": {
                    "tools": True, "input": ["text"], "output": ["text"],
                    "reasoning": {"supported": True, "effort": ["low", "medium", "high"],
                                  "toggle": True},
                },
                "compatibility": {"reasoningField": "reasoning_content"},
                "settings": {"reasoningEffort": effort},
                "limit": {"context": context, "input": context - 16384, "output": 16384},
                # Strata ignores reasoning_effort; it does honour a token cap.
                "variants": [{"id": "capped", "body": {
                    "reasoning_budget_tokens": variant.get("budget", 4096)}}],
            }},
        }},
    }


def prompt_for(task):
    message = git("show", "-s", "--format=%B", task["commit"])
    message = re.sub(r"(?m)^Co-Authored-By:.*$", "", message).strip()
    tests = "\n".join(f"- {p}" for p in changed(task, tests=True))
    packages = " ".join(f"-p {c}" for c in task["crates"])
    return (
        "Implement the change described below in this Rust workspace. The tests for it "
        f"are already in place and fail now:\n{tests}\n\n"
        "Change only non-test source files. Do not commit. You are done when "
        f"`cargo test {packages}` passes.\n\n--- change description ---\n{message}\n"
    )


def interface(task):
    """Signatures of the new items the hidden tests call, which no one could guess."""
    commit = task["commit"]
    declaration = r"^[ \t]*(?:pub(?:\([^)]*\))?[ \t]+)?(?:fn|struct|enum|trait|const|static|type)[ \t]+(\w+)[^{;=]*"
    tests = changed(task, tests=True)
    diff = git("diff", "-U0", f"{commit}^", commit, "--", *tests)
    called = set(re.findall(r"\w+", "\n".join(l for l in diff.split("\n") if l.startswith("+"))))
    lines = []
    for path in changed(task, tests=False):
        if not path.endswith(".rs"):
            continue
        old = git("show", f"{commit}^:{path}") if exists(f"{commit}^", path) else ""
        known = {m[1] for m in re.finditer(declaration, old, re.M)}
        for match in re.finditer(declaration, git("show", f"{commit}:{path}"), re.M):
            if match[1] in called and match[1] not in known:
                lines.append(f"{path}: {' '.join(match[0].split())}")
    return lines


def hard_prompt(task, whole_message=False):
    """No tests in the tree; the change is told by its title or its whole message."""
    text = git("show", "-s", "--format=%B" if whole_message else "--format=%s", task["commit"])
    text = re.sub(r"(?m)^Co-Authored-By:.*$", "", text).strip()
    told = "description" if whole_message else "title"
    packages = " ".join(f"-p {c}" for c in task["crates"])
    prompt = (
        f"Implement this change in the Rust workspace:\n\n{text}\n\n"
        f"Only that {told} is given. Find out from the code and the documents in the "
        "repository what has to change. Tests you cannot see will judge the result. "
        f"Do not commit. `cargo test {packages}` must not get worse.\n"
    )
    needed = interface(task)
    if needed:
        prompt += ("\nThose tests call these new items, so they must exist with these "
                   "signatures:\n" + "\n".join(f"- {line}" for line in needed) + "\n")
    return prompt


def grade(task, tree, home, out):
    """Judge only the model's non-test sources, on a clean copy of the start tree."""
    clean = out / "grade"
    start_tree(task, clean)
    touched = []
    for source in tree.glob("crates/**/*"):
        path = source.relative_to(tree).as_posix()
        if source.is_symlink() or not source.is_file() or TEST_FILE.search(path):
            continue
        target = clean / path
        if not target.exists() or target.read_bytes() != source.read_bytes():
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, target)
            touched.append(path)
    results = run_tests(task, clean, home, out / "grade.log")
    shutil.rmtree(clean)
    failed = [n for n in task["must_pass"] if not results.get(n)]
    broken = [n for n in task["must_keep"] if not results.get(n)]
    return {"passed": not failed and not broken, "built": bool(results),
            "failed": len(failed), "broken": len(broken), "touched": touched}


def run(args):
    variant = json.loads((HERE / "variants" / f"{args.variant}.json").read_text())
    tasks = json.loads(VALIDATED.read_text())
    if args.only:
        tasks = [t for t in tasks if t["commit"] in args.only]
    root = WORK / "runs" / args.variant
    # One home per variant: opencode downloads its plug-in once.
    home = root / "home"
    config = home / ".config/opencode"
    config.mkdir(parents=True, exist_ok=True)
    (config / "opencode.json").write_text(json.dumps(opencode_config(variant), indent=1))
    for task in tasks:
        out = root / (task["commit"] + (f".a{args.attempt}" if args.attempt else ""))
        if (out / "result.json").exists() and not args.again:
            continue
        # A dead server would otherwise be recorded as a row of failed tasks.
        urllib.request.urlopen(f"{BASE_URL}/models", timeout=60).close()
        out.mkdir(parents=True, exist_ok=True)
        tree = out / "tree"
        hard = variant.get("hard", False)
        start_tree(task, tree, tests=not hard)
        prompt = hard_prompt(task, variant.get("message", False)) if hard else prompt_for(task)
        (out / "prompt.txt").write_text(prompt)
        if "instructions" in variant:
            shutil.copyfile(HERE / variant["instructions"], tree / "AGENTS.md")
        for source in tree.glob("crates/**/*.rs"):
            os.utime(source)
        # The target directory is shared: without this the model could read the
        # symbols of another commit's build, its own solution included.
        crates = " ".join(f"-p {c.name}" for c in sorted((tree / "crates").iterdir()))
        sandbox(tree, home, ["sh", "-c", f"cargo clean {crates}; cargo clean --release {crates}"],
                net=False, timeout=600, log=out / "clean.log")
        opencode = ["opencode", "run", "--standalone", "--auto", "--format", "json"]
        if "budget" in variant:
            opencode += ["--model", f"strata/{MODEL}#capped"]
        began = time.time()
        code = sandbox(tree, home, [*opencode, prompt], net=True,
                       timeout=args.timeout, log=out / "agent.jsonl")
        verdict = grade(task, tree, home, out)
        repairs = 0
        # Test output would reveal hidden tests, so a hard run is never repaired.
        limit = 0 if hard else variant.get("repairs", 0)
        while not verdict["passed"] and repairs < limit and code != 124:
            repairs += 1
            tail = (out / "grade.log").read_text(errors="replace")[-6000:]
            retry = ("The tests still fail. Fix the non-test sources.\n\n"
                     f"--- cargo test output (end) ---\n{tail}")
            code = sandbox(tree, home, [*opencode, "--continue", retry], net=True,
                           timeout=args.timeout, log=out / f"repair{repairs}.jsonl")
            verdict = grade(task, tree, home, out)
        verdict |= {"commit": task["commit"], "exit": code, "repairs": repairs,
                    "seconds": round(time.time() - began)}
        (out / "result.json").write_text(json.dumps(verdict, indent=1))
        print(json.dumps(verdict), flush=True)


def rescore(_args):
    """Drop hidden tests and judge the saved grading logs again."""
    tasks = {}
    for task in json.loads(VALIDATED.read_text()):
        hidden = hidden_tests(task)
        task["must_pass"] = [n for n in task["must_pass"] if n not in hidden]
        tasks[task["commit"]] = task
        if hidden:
            print(f"{task['commit']} hidden={len(hidden)} left={len(task['must_pass'])}")
    VALIDATED.write_text(json.dumps([t for t in tasks.values() if t["must_pass"]], indent=1))
    for path in sorted((WORK / "runs").glob("*/*/result.json")):
        verdict = json.loads(path.read_text())
        task = tasks.get(verdict["commit"])
        if not task or not task["must_pass"]:
            path.rename(path.with_name("invalid.json"))
            continue
        results = parse_results(path.with_name("grade.log"))
        verdict["failed"] = sum(not results.get(n) for n in task["must_pass"])
        verdict["broken"] = sum(not results.get(n) for n in task["must_keep"])
        verdict["passed"] = not verdict["failed"] and not verdict["broken"]
        path.write_text(json.dumps(verdict, indent=1))


# ---- report ---------------------------------------------------------------

def report(_args):
    print(f"{'variant':16} {'passed':>9} {'built':>6} {'timeout':>8} {'median s':>9}")
    for root in sorted((WORK / "runs").glob("*")):
        rows = [json.loads(p.read_text()) for p in root.glob("*/result.json")]
        if not rows:
            continue
        seconds = sorted(r["seconds"] for r in rows)
        print(f"{root.name:16} {sum(r['passed'] for r in rows):4}/{len(rows):<4} "
              f"{sum(r['built'] for r in rows):6} {sum(r['exit'] == 124 for r in rows):8} "
              f"{seconds[len(seconds) // 2]:9}")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(required=True)
    p = sub.add_parser("mine")
    p.add_argument("--since", default="2026-09-01")
    p.add_argument("--until", default="now")
    p.add_argument("--exclude", nargs="*", default=[], help="tasks files whose commits are left out")
    p.add_argument("--limit", type=int, default=45)
    p.set_defaults(func=mine)
    p = sub.add_parser("validate")
    p.add_argument("--want", type=int, default=24)
    p.set_defaults(func=validate)
    p = sub.add_parser("check")
    p.add_argument("--only", nargs="*")
    p.set_defaults(func=check)
    p = sub.add_parser("run")
    p.add_argument("variant")
    p.add_argument("--only", nargs="*", help="run only these commits")
    p.add_argument("--again", action="store_true", help="redo tasks that have a result")
    p.add_argument("--timeout", type=int, default=1800)
    p.add_argument("--attempt", type=int, default=0, help="n-th sample of each task, kept apart")
    p.set_defaults(func=run)
    sub.add_parser("rescore").set_defaults(func=rescore)
    sub.add_parser("report").set_defaults(func=report)
    args = parser.parse_args()
    args.func(args)


if __name__ == "__main__":
    sys.exit(main())
