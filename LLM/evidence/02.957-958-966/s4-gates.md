# 02.957-958-966 S4 — gates

Status: done (gates 1-4 below). Branch
`backlog/957-958-966` in both repositories; pmtest HEAD `fbee71f2…` (clean,
no commit); portuale HEAD `e3d34331` plus this slice's docs-only changes.

Provenance: product binary `target/release/portuale`. The tree has not changed
since `e3d34331` except this slice's docs, and the workspace has **two
artifacts** of the same source, differing only by feature unification:

| build command | size | sha256 | mtime | used by |
|---|---|---|---|---|
| `cargo build --release` (default members) | `31 183 128` | `1020802245c25e5d0b3d82579b9752794d10fdbda217da5b7aa62507301d5933` | 23:11:31 | gates 1 and 2 |
| `cargo build --release -p portuale` (pmtest registry) | `31 175 864` | `d106e67da83d29ecbdbf7d9319ccf3ae6604b1f950a6f55301a469e290512907` | 23:24:23 | gate 3 beds |

(`cargo build --release -p portuale` relinks the narrower artifact; a
following `cargo build --release` relinks the workspace one.) Both are built
from the same `e3d34331` source, so the graded code is identical.
Host user uid 1000 (`vivo`), 2026-12-03/04 UTC.

## Gate 1 — fmt, clippy, build, workspace tests

One chained run through `LLM/tools/scope/scoperun.sh s4-cargo
/tmp/opencode/s4-cargo.log`:

- `cargo fmt --check`: clean.
- `cargo clippy --release --all-targets`: `Finished` with **zero warnings**
  (cargo reused the S2 artifacts: the working tree is byte-identical to
  `e3d34331`, which S2 built and clippied, so the fingerprint is the same).
- `cargo build --release`: `Finished`, binary up to date (the workspace tests
  run the built binary; a stale one panics at `self_exe.rs:56`).
- `cargo test --release` (whole workspace): **89 `test result: ok` blocks,
  4736 tests passed, 0 failed, 5 ignored** (the #658 RED test, the three
  `ebuild_phases::tests::terminal::inner_*` PTY children, one doc-test). No
  `FAILED`, no `panicked at`, no `error[` in the log.

## Gate 2 — contract suite (`scripts/pytest-parallel.sh`, pmtest)

Three full parallel runs (8 workers), fresh basetemps under `/var/tmp`
(the default `/var/tmp/pytest-parallel` holds residue the script could not
reclaim; `PMTEST_BASETEMP` pointed elsewhere):

| run | basetemp | log | result |
|---|---|---|---|
| 1 | `/var/tmp/pytest-parallel-957` | `/tmp/opencode/s4-pytest.log` | 1 failed, 5206 passed, 2 skipped, 2 xfailed, 1 xpassed (5212 nodes) |
| 2 | `/var/tmp/pytest-parallel-957b` | `/tmp/opencode/s4-pytest2.log` | same single failure (202.77 s) |
| 3 | `/var/tmp/pytest-parallel-957c` | `/tmp/opencode/s4-pytest3.log` | same single failure (203.14 s) |

The same suite, run serially (`JOBS=0` → `-n 0`, fresh basetemp
`/var/tmp/pytest-parallel-957s`, log `/tmp/opencode/s4-pytest-serial.log`):
**5207 passed, 2 skipped, 2 xfailed, 1 xpassed, rc 0** (791 s), same node
count as the parallel runs. That is the S2 count and the green verdict; the
parallel-only failure is the harness race below, not a test of this change.

The one failure is the same test in all three parallel runs, by name:

`pytests-contract-suite/test_check_world_mutants.py::test_a_mutation_that_changes_nothing_is_an_error_not_a_kill`

```
E       AssertionError: assert (not False and ['~ var/cache/edb/mtimedb'] == [])
E         Left contains one more item: '~ var/cache/edb/mtimedb'
```

No other test failed; no corpus drift became a failure (the 24 warnings are
the usual harvested-corpus drift warnings plus DeprecationWarnings); no
bless is implied or needed.

### Diagnosis — a shared-fixture race, not this branch

- Baseline: `LLM/evidence/09.889/baseline.txt` is a **cargo** baseline (its
  named failures are two worktree-setup artifacts: a missing `3rdparty/portage`
  and a missing `fixtures` symlink); it records no pytest result at all, so
  there is no pytest name baseline to diff against. The name-diff is therefore
  "one name appears":
  `test_check_world_mutants.py::test_a_mutation_that_changes_nothing_is_an_error_not_a_kill`.
  No other name appears in any of the three runs.
- The file in the diff, `fixtures/var/cache/edb/mtimedb`, is gitignored
  runtime state, and the suite itself rewrites it during a session:
  `seed_updates_record(FIXTURES_ROOT, configroot_updates_dirs(cfg))` at
  `test_portuale.py:2141,2323,2389,2471,3057,3150,3257` merges a scratch
  configroot key into the *shared* fixtures record (why the record keeps
  growing: run 3 added 18 keys such as
  `/var/tmp/pytest-parallel-957c/popen-gw1/test_emerge_default_opts_from_0/configroot/...`).
  The mutation harness copies the fixture tree twice
  (`check-world-mutants.py` `run()`: once for `before`, once per operator)
  and its `copy_tree`/`snapshot` filter only the lock names
  (`volatile_names.is_volatile_name`), not `mtimedb`.
- Controlled repro with no product code: a throwaway writer that merges a
  fresh `updates` key into `fixtures/var/cache/edb/mtimedb` (the same shape
  and atomic rename `seed_updates_record` uses) plus the single test →
  `1 failed`, the identical assertion. With the writer stopped the same
  single test passes (`1 passed`), and the whole file passes serially
  (`5 passed in 10.12 s`, `/var/tmp/pxvenv/bin/python -m pytest
  pytests-contract-suite/test_check_world_mutants.py`).
- Nothing this branch changes is on that path: the diff touches
  `emerge_build/scheduler.rs` (`pretend_one_entry`, the source pretend pass),
  `manifest_check.rs`, and two test modules; `mrg --check-world` runs no
  ebuild phase, no source pretend and no pointer query. This is the #754 /
  #267 / #757 family (a mutable file in the shared fixtures tree racing the
  harness's two copies), now on `mtimedb` instead of the vdb lockfile.
- The same file's own `test_volatile_lock_names_are_not_tree_content` (#754)
  and the `extra=("mtimedb")` copy sites (#757) show the established fix
  shape; applying it to `check-world-mutants.py` is a pmtest change outside
  this slice and would need its own commit/bless decision.

The fixture file was restored to its pre-experiment bytes after the hammer
(`md5 ac0a171a000b821236961c4c1e847dc2`, 595 `updates` keys); the pmtest
working tree is clean.

## Gate 3 — merge path: glibc + bash source merges, then L0

Full record: `LLM/evidence/merge-gate-backlog-957-958-966.md` (the
pair_check-mandated name; see the naming note there).

- `l1-merge-from-binpkg.sh` was **not** run: it merges binaries, and binary
  entries pretend through `pretend_binary_entry_from_path`, never through the
  changed `pretend_one_entry`. Structural, as the plan says.
- `L3_PM=portuale … l3-source-parity.sh atomlists/l3-smoke.txt` (the bed's
  source half): scope `STOPPED`, **rc 0**,
  `differential-test-bed/logs/l3-20261204T000012Z`. `sys-libs/glibc`
  `2.43-r2 → 2.43-r4` and `app-shells/bash` `5.3_p15 → 5.3_p20-r1` were built
  from source and merged by portuale (5/5 atoms, `portuale.exit` 0). glibc's
  real `pkg_pretend` ran (`>>> Running pre-merge checks for
  sys-libs/glibc-2.43-r4`) after the new tree check; zero tree-check
  refusals in the 40 MB merge log; health `0 failure(s) introduced by the
  merge`.
- `differential-test-bed/run/l0-resolver.sh` once: scope `STOPPED`, **rc 0**,
  `logs/l0-20261204T000606Z`, 120 probes / 91 clean / 104 explained /
  **0 UNEXPLAINED** / 0 invariants on either side — identical to the
  pre-branch baseline `l0-20261203T193247Z`.
- No `cargo build` ran while a bed scope was active: the cargo gate finished
  before either bed started, and each bed's `ensure_pm_built` was a no-op
  relink (`Finished … in 0.09 s` / `0.13 s`) at its own start, before the
  containers. The beds then ran to completion with no concurrent cargo.

## Gate 4 — doc status

`python3 LLM/tools/doc_status_check.py`: **39 violations, all rule (c)**, and
the output is byte-identical to the pre-edit run
(`/tmp/opencode/docstatus-before.txt` vs `-after.txt`, `diff` empty). The
edits (backlog #957/#966 DONE, plan `Status: done`, the queue entries,
this evidence) add no violation; #957, #958 and #966 trigger none (none of
the 39 lines names them). The 39 are the known pre-existing rule-(c) rows.

No corpus bless was run or is needed: no pin moved and the only failing test
is the harness race above (no `CorpusDrift` became a failure).

## Tree state at the end of S4

`git status` in portuale: docs-only (`LLM/backlog-tasks.md`,
`LLM/02.957-958-966-gate-residues.opus.md`, `LLM/what-this-proves.md`, two new
evidence files). `../pmtest`: clean, HEAD unchanged at `fbee71f2`.
