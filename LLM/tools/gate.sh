#!/bin/sh
# Full verification gate (AGENTS.md step 8), run from the portuale repo root.
# Writes logs to $1 (default: a fresh mktemp dir) and prints a one-screen
# summary: fmt/clippy status, cargo test totals + failing names, contract
# suite tail + failing names. Never run it while a bed run is active.
set -u
# Never read the caller's stdin: a test that reads a non-terminal stdin (genlop -p)
# blocks for ever on the open pipe a background launcher passes down.
exec </dev/null
cd "$(dirname "$0")/../.." || exit 2
# An empty $1 would resolve OUT to $PWD (and the refusal path below would
# delete it): refuse it before anything else (#762).
if [ $# -ge 1 ] && [ -z "$1" ]; then
    echo "gate: the output directory argument is empty; pass a path or none" >&2
    exit 2
fi
if [ $# -ge 1 ]; then
    OUT=$1
    if [ -e "$OUT" ]; then out_created=; else out_created=1; fi
else
    OUT=$(mktemp -d "${TMPDIR:-/var/tmp}/gate.XXXXXX") || exit 2
    out_created=1
fi
mkdir -p "$OUT"; OUT=$(cd "$OUT" && pwd)

# Space preflight, once (backlog #756, #762): a full contract-suite run leaves
# ~11 GB and ~1.8 M inodes in $OUT/pytest, and a nearly full mount fails the
# suite with ENOSPC, not with a real test failure. Refuse before any work --
# and before the doc checks write into $OUT, so a refusal leaves nothing behind
# (and only ever removes a directory gate.sh itself created).
sh LLM/tools/check-work-space.sh --basetemp "$OUT" >"$OUT/work_space.txt" 2>&1
rc=$?
echo "work-space rc=$rc"; sed 's/^/  /' "$OUT/work_space.txt"
if [ $rc -ne 0 ]; then
    echo "gate: free space on /tmp and /var/tmp first (see above); logs: $OUT"
    [ -n "${out_created:-}" ] && rm -rf "$OUT"
    exit 2
fi

# Every step runs even after a failure. Failed step names collect in $fail,
# and the script exits 1 at the end if there are any.
fail=
step_ok() { [ "$2" -eq 0 ] || fail="$fail $1"; }

# Doc checks (plan 02.493 Task 3): cheap, no cargo. ALLOW in doc_status_check.py
# is shrink-only, so compare it with main's copy. Until the checker is merged
# to main that file does not exist there: the comparison is then skipped.
BASE_CHECK="$OUT/doc_status_check.main.py"
if git show main:LLM/tools/doc_status_check.py >"$BASE_CHECK" 2>/dev/null; then
    python3 LLM/tools/doc_status_check.py --allow-base "$BASE_CHECK" >"$OUT/doc_status.txt" 2>&1
else
    python3 LLM/tools/doc_status_check.py >"$OUT/doc_status.txt" 2>&1
fi
rc=$?; echo "doc-status rc=$rc"; sed 's/^/  /' "$OUT/doc_status.txt" | grep -v ': OK$'
step_ok doc_status "$rc"
python3 LLM/tools/skills_check.py >"$OUT/skills.txt" 2>&1
rc=$?; echo "skills rc=$rc"; sed 's/^/  /' "$OUT/skills.txt" | grep -v ': OK$'
step_ok skills "$rc"
python3 LLM/tools/cut_registry_check.py >"$OUT/cut_registry.txt" 2>&1
rc=$?; echo "cut-registry rc=$rc"; sed 's/^/  /' "$OUT/cut_registry.txt" | grep -v ': OK$'
step_ok cut_registry "$rc"
# Pairing / merge-path gate evidence (plan 02.493 Task 4).
sh LLM/tools/pair_check.sh >"$OUT/pair_check.txt" 2>&1
rc=$?; echo "pair-check rc=$rc"; sed 's/^/  /' "$OUT/pair_check.txt" | grep -v ': OK$'
step_ok pair_check "$rc"

cargo fmt --check >"$OUT/fmt.txt" 2>&1; rc=$?; echo "fmt rc=$rc"
step_ok fmt "$rc"
cargo clippy --release --all-targets >"$OUT/clippy.txt" 2>&1
rc=$?; warnings=$(grep -c '^warning' "$OUT/clippy.txt")
echo "clippy rc=$rc warnings=$warnings"
# Zero warnings is the project rule, so a warning fails the clippy step too.
if [ "$rc" -ne 0 ] || [ "$warnings" -ne 0 ]; then fail="$fail clippy"; fi
# Unit tests in crates/portuale exec target/release/portuale, which
# `cargo test` does not build: build it first, or they run a stale binary.
cargo build --release >"$OUT/build.txt" 2>&1; rc=$?; echo "build rc=$rc"
step_ok build "$rc"
cargo test --release --no-fail-fast >"$OUT/test.txt" 2>&1; rc=$?; echo "test rc=$rc"
step_ok test "$rc"
grep -E '^test result' "$OUT/test.txt" |
    awk '{p+=$4; f+=$6} END {print "  passed", p, "failed", f, "in", NR, "suites"}'
grep -E '^test .* \.\.\. FAILED$' "$OUT/test.txt" | sed 's/^/  /'

git -C ../pmtest checkout -- fixtures/
git -C ../pmtest clean -fdq fixtures/
JOBS=16 ../pmtest/scripts/pytest-parallel.sh -rfE --basetemp="$OUT/pytest" \
    >"$OUT/contract.txt" 2>&1
rc=$?; echo "contract rc=$rc"
step_ok contract "$rc"
tail -1 "$OUT/contract.txt" | sed 's/^/  /'
grep -E '^(FAILED|ERROR) ' "$OUT/contract.txt" | sed 's/^/  /'
echo "logs: $OUT"
if [ -n "$fail" ]; then
    echo "gate: failed steps:$fail"
    exit 1
fi
exit 0
