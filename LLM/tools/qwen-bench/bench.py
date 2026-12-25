#!/usr/bin/env python3
"""Measure how well a local model writes portuale code.

Each task is a real commit: the model gets the parent tree plus the commit's
tests and must make those tests pass. See README.md.

Usage: bench.py mine | validate | check | run VARIANT | requality VARIANT | rescore | report
"""

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import time
import tomllib
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
PMTEST = REPO.parent / "pmtest"
WORK = Path(os.environ.get("PORTUALE_BENCH_WORK", Path.home() / ".cache/portuale-bench"))
TASKS = Path(os.environ.get("PORTUALE_BENCH_TASKS", HERE / "tasks.json"))
# The expected test names are large and rebuilt by `validate`, so stay outside git.
VALIDATED = Path(os.environ.get("PORTUALE_BENCH_VALIDATED", WORK / "validated.json"))
# A second set of tasks builds in its own target dir, so it never waits on a live run's cargo lock.
TARGET = Path(os.environ.get("PORTUALE_BENCH_TARGET", WORK / "target"))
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


def sandbox(tree, home, cmd, *, net, timeout, log, target=None):
    """Run cmd with the tree at /work and nothing else of the user's visible."""
    cargo = WORK / "cargo"
    opencode = Path.home() / ".opencode/bin"
    target = target or TARGET
    for path in (home / ".cargo/registry", home / ".cargo/git", target, tree):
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
        "--ro-bind", str(Path.home() / ".cargo/bin"), "/opt/cargo-bin",
        "--ro-bind", str(HERE / "shim"), "/opt/shim",
        "--ro-bind", str(PMTEST / "fixtures"), "/pmtest/fixtures",
        "--bind", str(tree), "/work",
        "--bind", str(target), "/target",
        "--clearenv",
        "--setenv", "HOME", "/home/bench",
        "--setenv", "PATH", "/opt/shim:/usr/bin:/usr/sbin:/opt/opencode:/opt/cargo-bin",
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


def add_dev_dependencies(task, tree):
    """Add to the tree the dev-dependencies the commit's tests came with, which no
    prompt names. Returns {manifest: earlier text} to put them back."""
    commit, earlier = task["commit"], {}
    names = git("diff", "--name-only", f"{commit}^", commit, "--", "crates/*/Cargo.toml")
    for path in names.split():
        manifest = tree / path
        if not manifest.is_file() or not exists(commit, path):
            continue
        wanted = git("show", f"{commit}:{path}")
        old = git("show", f"{commit}^:{path}") if exists(f"{commit}^", path) else ""
        text = manifest.read_text()
        dev = lambda source: tomllib.loads(source).get("dev-dependencies", {})
        lines = [re.search(rf"(?m)^{re.escape(name)}\b.*$", wanted)
                 for name in dev(wanted).keys() - dev(old).keys() - dev(text).keys()]
        added = "".join(f"{line[0]}\n" for line in lines if line)
        if added:
            head = "[dev-dependencies]\n"
            earlier[manifest] = text
            manifest.write_text(text.replace(head, head + added, 1) if head in text
                                else f"{text}\n{head}{added}")
    return earlier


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
    earlier = add_dev_dependencies(task, tree)
    sandbox(tree, home, ["sh", "-c", script, "sh", *packages],
            net=False, timeout=600, log=log)
    # The patch is measured and shown as the model wrote it.
    for manifest, text in earlier.items():
        manifest.write_text(text)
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


def declarations(source):
    """{(kind, name): [text]} of a Rust file: a fn's signature, a struct's or enum's
    whole definition. Line comments are dropped."""
    source = re.sub(r"(?m)^[ \t]*//.*\n", "", source)
    found = {}
    head = r"(?m)^[ \t]*(?:pub(?:\([^)]*\))?[ \t]+)?(fn|struct|enum)[ \t]+(\w+)"
    for match in re.finditer(head, source):
        kind, depth, end = match[1], 0, match.end()
        while end < len(source):
            char = source[end]
            if char in "([":
                depth += 1
            elif char in ")]":
                depth -= 1
            elif depth == 0 and char in "{;":
                break
            end += 1
        if kind != "fn" and source[end:end + 1] == "{":
            braces = 0
            while end < len(source):
                braces += {"{": 1, "}": -1}.get(source[end], 0)
                end += 1
                if not braces:
                    break
        text = " ".join(source[match.start():end].split())
        found.setdefault((kind, match[2]), []).append(text)
    return found


def shapes(task):
    """Every fn signature and struct or enum definition the commit adds or changes
    and the hidden tests depend on: what a prompt needs so the tests can compile."""
    commit = task["commit"]
    diff = git("diff", "-U0", f"{commit}^", commit, "--", *changed(task, tests=True))
    called = set(re.findall(r"\w+", "\n".join(l for l in diff.split("\n") if l.startswith("+"))))
    # A changed item may be called on a line the commit left alone.
    named = called | {word for path in changed(task, tests=True) if exists(commit, path)
                      for word in re.findall(r"\w+", git("show", f"{commit}:{path}"))}
    lines = []
    for path in changed(task, tests=False):
        if not path.endswith(".rs"):
            continue
        old = declarations(git("show", f"{commit}^:{path}") if exists(f"{commit}^", path) else "")
        for key, texts in declarations(git("show", f"{commit}:{path}")).items():
            before = old.get(key, [])
            fields = set()
            # A new type the tests never name is the model's own business.
            if key[0] != "fn" and before:
                fields = set(re.findall(r"\w+", " ".join(texts))) - set(
                    re.findall(r"\w+", " ".join(before)))
            lines += [f"{path}: {text}" for text in texts
                      if text not in before
                      and (key[1] in (named if before else called) or fields & called)]
    return lines


def hard_prompt(task, whole_message=False, prompts=None):
    """No tests in the tree; the change is told by its title, its whole message or,
    with `prompts`, by the text of the file named by the task's `prompt`."""
    packages = " ".join(f"-p {c}" for c in task["crates"])
    if prompts and task.get("prompt"):
        text = (HERE / prompts / f"{task['prompt']}.md").read_text().strip()
        prompt = (f"{text}\n\nTests you cannot see will judge the result. "
                  f"Do not commit. `cargo test {packages}` must not get worse. You do not "
                  "have to check that yourself: do not run the whole test suite, it is run "
                  "for you afterwards, and some of its tests hang in this sandbox. Build "
                  "your change and run only the tests that concern it, by name or module, "
                  "under `timeout 600`.\n")
    else:
        text = git("show", "-s", "--format=%B" if whole_message else "--format=%s", task["commit"])
        text = re.sub(r"(?m)^Co-Authored-By:.*$", "", text).strip()
        told = "description" if whole_message else "title"
        prompt = (
            f"Implement this change in the Rust workspace:\n\n{text}\n\n"
            f"Only that {told} is given. Find out from the code and the documents in the "
            "repository what has to change. Tests you cannot see will judge the result. "
            f"Do not commit. `cargo test {packages}` must not get worse.\n"
        )
    if prompts:
        needed, told = shapes(task), ("Those tests depend on these items, so they must "
                                      "exist exactly as written here:")
    else:
        needed, told = interface(task), ("Those tests call these new items, so they must "
                                         "exist with these signatures:")
    if needed:
        prompt += f"\n{told}\n" + "\n".join(f"- {line}" for line in needed) + "\n"
    return prompt


def adapt_tests(task, tree, clean):
    """Take the model's test files and add the commit's changes to them, so a changed
    signature is not a failure when the model updated its callers. False if the
    commit's changes do not apply."""
    commit = task["commit"]
    ours = {p.relative_to(tree).as_posix() for p in tree.glob("crates/**/*.rs") if p.is_file()}
    wanted = changed(task, tests=True)
    for path in {p for p in ours if TEST_FILE.search(p)} | set(wanted):
        target = clean / path
        if path in ours:
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(tree / path, target)
        else:
            target.unlink(missing_ok=True)
    for path in wanted:
        diff = git("diff", f"{commit}^", commit, "--", path)
        applied = subprocess.run(
            ["patch", "-p1", "-F3", "--forward", "--no-backup-if-mismatch", "-r", "-"],
            input=diff, text=True, cwd=clean, capture_output=True)
        if applied.returncode:
            return False
    return True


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
    adapted = False
    if not results and adapt_tests(task, tree, clean):
        results = run_tests(task, clean, home, out / "grade.log")
        adapted = bool(results)
    quality = measure_quality(task, clean, home, out, touched, bool(results))
    shutil.rmtree(clean)
    failed = [n for n in task["must_pass"] if not results.get(n)]
    broken = [n for n in task["must_keep"] if not results.get(n)]
    return {"passed": not failed and not broken, "built": bool(results),
            "failed": len(failed), "broken": len(broken), "touched": touched,
            "adapted_tests": adapted} | quality


def lint(clean, home, out, touched, target=None):
    """Clippy warnings and errors, and rustfmt differences, in the touched crates."""
    crates = sorted({p.split("/")[1] for p in touched if p.startswith("crates/")})
    packages = [arg for crate in crates for arg in ("-p", crate)]
    quality = {}
    if packages:
        sandbox(clean, home, ["cargo", "clippy", "--offline", "--all-targets", *packages,
                              "--message-format", "short"],
                net=False, timeout=1800, log=out / "clippy.log", target=target)
        text = (out / "clippy.log").read_text(errors="replace")
        # A missing tool must read as unknown, never as zero warnings.
        missing = "no such command" in text
        # Only what lands in the files the model touched, each place once: the
        # lib and test builds repeat a warning, and other files have their own.
        found = set(re.findall(r"^(\S+?:\d+:\d+): (warning|error)", text, re.M))
        mine = lambda kind: len({loc for loc, k in found if k == kind
                                 and loc.split(":")[0] in touched})
        quality["clippy_warnings"] = None if missing else mine("warning")
        quality["clippy_errors"] = None if missing else mine("error")
        sandbox(clean, home, ["cargo", "fmt", *packages, "--check"],
                net=False, timeout=300, log=out / "fmt.log", target=target)
        fmt = (out / "fmt.log").read_text(errors="replace")
        quality["fmt_diffs"] = None if "no such command" in fmt or "not installed" in fmt \
            else fmt.count("Diff in ")
    return quality


def measure_quality(task, clean, home, out, touched, built, target=None):
    """Beyond pass/fail: clippy and rustfmt on what the model touched, and its
    patch next to the real one. Saves model.diff and real.diff for a reader."""
    quality = lint(clean, home, out, touched, target) if built else {}
    chunks = []
    for path in touched:
        old = subprocess.run(["git", "-C", REPO, "show", f"{task['commit']}^:{path}"],
                             capture_output=True)
        before = out / "grade.before"
        before.write_bytes(old.stdout if old.returncode == 0 else b"")
        chunks.append(subprocess.run(
            ["git", "diff", "--no-index", "--no-color", "--src-prefix=", "--dst-prefix=",
             str(before), str(clean / path)], capture_output=True).stdout.decode(errors="replace")
            .replace(str(before).lstrip("/"), f"a/{path}").replace(str(clean / path).lstrip("/"), f"b/{path}"))
    (out / "grade.before").unlink(missing_ok=True)
    (out / "model.diff").write_text("".join(chunks))
    real = git("diff", "--no-color", f"{task['commit']}^", task["commit"], "--", *changed(task, tests=False))
    (out / "real.diff").write_text(real)
    count = lambda diff, sign: sum(1 for l in diff.splitlines()
                                   if l.startswith(sign) and not l.startswith(sign * 3))
    model = "".join(chunks)
    real_files = set(changed(task, tests=False))
    quality |= {"lines_added": count(model, "+"), "lines_removed": count(model, "-"),
                "real_added": count(real, "+"), "real_removed": count(real, "-"),
                "real_files": len(real_files), "shared_files": len(real_files & set(touched))}
    return quality


SERVER_LOG = os.environ.get("PORTUALE_BENCH_SERVER_LOG")
SPEED = re.compile(r"(prompt )?eval time =\s+([\d.]+) ms /\s+(\d+) (?:tokens|runs)", re.M)


def server_log_size():
    return Path(SERVER_LOG).stat().st_size if SERVER_LOG else 0


def server_speed(mark):
    """Tokens per second the server reported while the agent ran: prompt and generation.
    Needs PORTUALE_BENCH_SERVER_LOG, the llama-server log; empty otherwise."""
    if not SERVER_LOG:
        return {}
    with open(SERVER_LOG, "rb") as log:
        log.seek(mark)
        text = log.read().decode(errors="replace")
    totals = {"": [0.0, 0], "prompt ": [0.0, 0]}
    for prompt, ms, tokens in SPEED.findall(text):
        totals[prompt][0] += float(ms)
        totals[prompt][1] += int(tokens)
    rate = lambda t: round(t[1] / t[0] * 1000, 2) if t[0] else None
    return {"gen_tokens_per_s": rate(totals[""]), "gen_tokens": totals[""][1],
            "prompt_tokens_per_s": rate(totals["prompt "]), "prompt_tokens": totals["prompt "][1]}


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
        prompt = hard_prompt(task, variant.get("message", False), variant.get("prompts")) if hard else prompt_for(task)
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
        mark = server_log_size()
        began = time.time()
        code = sandbox(tree, home, [*opencode, prompt], net=True,
                       timeout=args.timeout, log=out / "agent.jsonl")
        speed = server_speed(mark)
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
                    "seconds": round(time.time() - began)} | speed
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


def complexity(path):
    """Cyclomatic and cognitive complexity of one Rust file, summed; None if unreadable."""
    probe = subprocess.run(["rust-code-analysis-cli", "-p", path, "-m", "-O", "json"],
                           capture_output=True)
    try:
        metrics = json.loads(probe.stdout)["metrics"]
        return metrics["cyclomatic"]["sum"], metrics["cognitive"]["sum"]
    except (ValueError, KeyError):
        return None


def added_line_numbers(diff):
    """{path: set of new-file line numbers} for the lines a unified diff adds."""
    added, path, line = {}, None, 0
    for text in diff.splitlines():
        if text.startswith("+++ "):
            path = text[4:].removeprefix("b/")
            added.setdefault(path, set())
        elif text.startswith("@@"):
            line = int(re.search(r"\+(\d+)", text).group(1))
        elif path and text.startswith("+"):
            added[path].add(line)
            line += 1
        elif path and not text.startswith("-"):
            line += 1
    return added


def covered_lines(lcov):
    """{path: {line: hit count}} from an lcov file."""
    table, path = {}, None
    for text in lcov.read_text(errors="replace").splitlines():
        if text.startswith("SF:"):
            path = text[3:].removeprefix("/work/")
            table.setdefault(path, {})
        elif text.startswith("DA:") and path:
            number, hits = text[3:].split(",")[:2]
            table[path][int(number)] = int(hits)
    return table


def deep_quality(task, clean, home, out, touched, target):
    """Coverage of the lines the model added, and complexity next to the real patch."""
    quality = {}
    packages = [arg for crate in sorted({p.split("/")[1] for p in touched}) for arg in ("-p", crate)]
    lcov = clean / "lcov.info"
    # Tests that hang in the sandbox can be left out of the coverage run.
    names = os.environ.get("PORTUALE_BENCH_COV_SKIP", "").split()
    skip = " -- " + " ".join(f"--skip {name}" for name in names) if names else ""
    # The tests run on the model's code, so keep them inside the sandbox.
    sandbox(clean, home, ["sh", "-c", "export RUSTC_BOOTSTRAP=1; cargo build -p portuale && "
            "cargo llvm-cov --offline --ignore-run-fail --lcov "
            # The portuale crate's integration tests are too slow to instrument.
            f"{'--lib ' if 'portuale' in packages else ''}"
            f"--output-path /work/lcov.info {' '.join(packages)}{skip}"],
            net=False, timeout=3600, log=out / "coverage.log", target=target)
    if lcov.exists():
        table = covered_lines(lcov)
        added = added_line_numbers((out / "model.diff").read_text())
        executable = hit = 0
        for path, lines in added.items():
            for number in lines:
                count = table.get(path, {}).get(number)
                if count is not None:
                    executable += 1
                    hit += count > 0
        quality |= {"added_executable": executable, "added_covered": hit}
    scratch = out / "complexity"
    scratch.mkdir(exist_ok=True)
    totals = {"parent": [0, 0], "model": [0, 0], "real": [0, 0]}
    for path in touched:
        for label, source in (("model", clean / path),):
            found = complexity(source)
            if found:
                totals[label] = [a + b for a, b in zip(totals[label], found)]
        for label, rev in (("parent", f"{task['commit']}^"), ("real", task["commit"])):
            shown = subprocess.run(["git", "-C", REPO, "show", f"{rev}:{path}"], capture_output=True)
            if shown.returncode:
                continue
            copy = scratch / "file.rs"
            copy.write_bytes(shown.stdout)
            found = complexity(copy)
            if found:
                totals[label] = [a + b for a, b in zip(totals[label], found)]
    shutil.rmtree(scratch)
    for label, (cyclomatic, cognitive) in totals.items():
        quality[f"cyclomatic_{label}"] = cyclomatic
        quality[f"cognitive_{label}"] = cognitive
    return quality


def requality(args):
    """Redo clippy, rustfmt and the diffs of finished runs, without the model.
    Builds in its own target dir, at low priority, so a live run is not disturbed."""
    tasks = {t["commit"]: t for t in json.loads(VALIDATED.read_text())}
    root = WORK / "runs" / args.variant
    home = root / "home"
    target = WORK / "target-requality"
    for path in sorted(root.glob("*/result.json")):
        out = path.parent
        verdict = json.loads(path.read_text())
        task = tasks[verdict["commit"]]
        log = out / "clippy.log"
        stale = not log.exists() or "no such command" in log.read_text(errors="replace")
        if not verdict["built"] or not (stale or args.again or "added_covered" not in verdict):
            continue
        clean = out / "grade"
        start_tree(task, clean)
        for rel in verdict["touched"]:
            (clean / rel).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(out / "tree" / rel, clean / rel)
        for source in clean.glob("crates/**/*.rs"):
            os.utime(source)
        if stale:
            verdict |= measure_quality(task, clean, home, out, verdict["touched"], True, target)
        if "added_covered" not in verdict or args.again:
            verdict |= deep_quality(task, clean, home, out, verdict["touched"], WORK / "target-cov")
        shutil.rmtree(clean)
        path.write_text(json.dumps(verdict, indent=1))
        print(verdict["commit"], {k: verdict.get(k) for k in ("clippy_warnings", "clippy_errors", "fmt_diffs")},
              flush=True)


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
    p = sub.add_parser("requality")
    p.add_argument("variant")
    p.add_argument("--again", action="store_true", help="redo runs that already have clippy numbers")
    p.set_defaults(func=requality)
    sub.add_parser("rescore").set_defaults(func=rescore)
    sub.add_parser("report").set_defaults(func=report)
    args = parser.parse_args()
    args.func(args)


if __name__ == "__main__":
    sys.exit(main())
