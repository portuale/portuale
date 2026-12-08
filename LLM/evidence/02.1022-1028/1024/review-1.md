BLOCK: 1
FIX: 4
NOTE: 5

## Findings

### B1 (BLOCK) The `--json` tests ride `--status`, so the new guard bypass is unpinned and the documented invocation is unverified
- Where: `crates/portuale/src/remote/tests/preflight.rs:539` and `:610`; `crates/portuale/src/mrg.rs:1436-1440` and `:1461-1468`
- What is wrong: Both JSON tests invoke the run with `--status --json`. The pre-existing guard already exempts `--status` (`!matches.get_flag("status")`), so those tests exercise only the `preflight.rs`/`plan.rs` JSON plumbing and **never** the new `preflight_only_remote` predicate; deleting the whole `mrg.rs` hunk leaves every new test green.
- Evidence:
  - `tests/preflight.rs:538-539` — comment: "`--status` bypasses today's `--json` refusal guard"; `:539` `preflight_only_run(&tree.root, &tree.work, &["--status", "--json"])`; `:610` `unreachable_run(&["--status", "--json"])`.
  - `mrg.rs:1461-1468` guard is `json && !status && !preflight_only_remote(&matches)`; with `--status` the `!status` term is false, so the guard is skipped regardless of `preflight_only_remote`.
  - `research.md:44` (the author's own phase-R note) states `--json --status` "the guard is skipped" today; `red.txt:93-95` says the same.
  - The only proof that bare `mrg --remote-hostname H --json` works is a hand smoke in `green.txt:87-92`, not a test. Running the gate with the `mrg.rs` hunk reverted would keep tests (c) and (d) passing, so Gate M gives false confidence.
- How to fix: Drive the JSON cases with bare `--json` (no `--status`) so `preflight_only_remote` is the reason the run is admitted, and keep an explicit `--status --json` case only if desired; then removing `mrg.rs:1436-1440,1461-1468` makes both tests fail.

### F1 (FIX) `preflight_only_remote` also matches `--pretend`, admitting `--json` into the local emerge codepath
- Where: `crates/portuale/src/mrg.rs:1436-1440`
- What is wrong: The predicate checks only hostname/atoms/binpkg, so `mrg --remote-hostname H --pretend --json` (no atoms, no binpkg) now slips past the refusal (was exit 2) and `to_emerge_argv` forwards `--json` into `pretend::run` (`pretend/args.rs:774` sets `opts.json`), changing the behaviour of a combination the entry does not cover.
- Evidence: `mrg.rs:1436-1440` has no `pretend` term; `mrg.rs:1287-1305` `to_emerge_argv` drops only `remote_*`/`vdb_*`, so `--json` is forwarded; `pretend/args.rs:774` handles it. The `--pretend` branch in `run` (`mrg.rs:1484-1486`) then runs locally.
- How to fix: Add `&& !matches.get_flag("pretend")` to `preflight_only_remote`.

### F2 (FIX) `--json` help text still names only `--check-world`/`--plan-world`
- Where: `crates/portuale/src/mrg.rs:140`
- What is wrong: `mrg --help` says "with --check-world: …; with --plan-world: …" while the code and `docs/remote-merge.md:385` now honour the preflight-only remote run; user-facing help disagrees with the docs. The OWNER QUESTION in `green.txt:106-108` ("avoid touching help-text pins") is unfounded — no test pins the string (the only `--help` test, `mrg.rs:2090`, checks exit 0).
- Evidence: `mrg.rs:140` help literal; `docs/remote-merge.md:385` documents the preflight-only behaviour; `grep` for the help text finds no assertion anywhere.
- How to fix: Extend the help string to name the preflight-only remote run (and its refusal elsewhere).

### F3 (FIX) The item line "JSON has a stable key order and escapes detail strings" has no test
- Where: `crates/portuale/src/remote/tests/preflight.rs:547-590`; `crates/portuale/src/remote/preflight.rs:422-446`
- What is wrong: The JSON test parses stdout into `serde_json::Value` and checks field presence; `Value` does not preserve/reveal key order, and every gate detail is a static ASCII string with nothing needing escape, so neither "stable key order" nor "escapes detail strings" is actually verified.
- Evidence: `tests/preflight.rs:547-590` only does `value.get("host"/"ok"/"unreachable"/"checks")` and per-check `get("name"/"ok"/"detail")`. `preflight.rs:422-446` builds the order with a `format!` literal and escapes via `json_string`, but nothing asserts the order or a quote/backslash case.
- How to fix: Assert the raw ordering (e.g. index of `"host"` < `"ok"` < `"checks"` < `"unreachable"`) and run one case with a hostname or detail containing a `"`/`\` to prove escaping.

### F4 (FIX) `preflight_json` takes four parameters instead of an `*Args` struct
- Where: `crates/portuale/src/remote/preflight.rs:422-427`
- What is wrong: `preflight_json(hostname: &str, checks: &[PreflightCheck], ok: bool, unreachable: bool)` is a new function with more than three parameters, against the batch rule ("new multi-argument functions take an `*Args` struct").
- Evidence: `preflight.rs:422-427`; callers `preflight.rs:480` and `plan.rs:520`.
- How to fix: Wrap the arguments in a small `*Args`/outcome struct (or derive `ok`/`unreachable` inside) so the signature is ≤3 parameters.

### N1 (NOTE) Per-check lines are added to the resolve and `--remote-binpkg` paths, but the docs scope them to the preflight-only run
- Where: `crates/portuale/src/remote/plan.rs:116-136` and `:557-577`; `docs/remote-merge.md:393-407`
- `print_preflight_report` prints `checks` in text mode for every caller, so the resolve path and the binpkg trial now emit the six `mrg:   <name>: ok|fail …` lines on stdout too, while the docs say "The preflight-only run … prints one … line per gate". No pmtest test breaks (they use substring `in`). Either scope the lines to the preflight-only run with a flag, or broaden the docs sentence.

### N2 (NOTE) A warn-only gate renders as `fail` beside an overall `ok`
- Where: `crates/portuale/src/remote/preflight.rs:455-470` (vdb-present check) and `:508-521` (text printer)
- A missing vdb yields `vdb-present: fail …` on stdout while the summary still prints `>>> Remote preflight H: ok` and exits 0. It is honest (`ok:false` per gate) but reads oddly; consider a distinct `warn` label or a docs sentence.

### N3 (NOTE) The `let _ = remove_dir_all` test idiom is acceptable
- Where: `crates/portuale/src/remote/tests/preflight.rs:462`
- It is test-only and matches the pre-existing idiom at the same file (`:148,198,275,396`), `S8Tree::drop` (`remote/tests/mod.rs:721`) and `mrg.rs` tests. `portage_util::TempDir` implements `Drop` (`crates/portage-util/src/temp_dir.rs:69`), so the explicit removal is additionally redundant but harmless. Not a production `let _ =`-silencing violation.

### N4 (NOTE) The unreachable tests do not isolate HOME/known_hosts
- Where: `crates/portuale/src/remote/tests/preflight.rs:424-463` and `:620-668`
- Unlike pmtest's `_remote_env`/`_remote_base`, these spawns do not set `HOME` or `-o UserKnownHostsFile=…`. Connection-refused short-circuits before host-key handling, so it is deterministic here, but pinning them would keep the tests hermetic and independent of the developer's ssh config.

### N5 (NOTE) Binary-gate failures have no per-check entry
- Where: `crates/portuale/src/remote/plan.rs:99-108` and `:538-550`
- `outcome.failures` gets the appended `bin_failures`, but `outcome.checks` does not, so a failing client-binary gate shows in the summary with no matching `mrg:   …: fail` line. Minor consistency gap.

## Checklist

1. **FAIL** — Acceptance line "`--json` … printing the same as one object" is not covered by the documented invocation (`mrg --remote-hostname H --json`): tests use `--status --json` (B1); the item line "JSON has a stable key order and escapes detail strings" is untested (F3). The other backlog lines (per-check lines, exit 0/1/255, docs update) each have a covering test: (a), (b), (d) in `tests/preflight.rs`.
2. **PASS with gap** — (a) `:471`, (b) `:505`, (c) `:536`, (d) `:597` fail by assertion when the `preflight.rs`/`plan.rs` change is reverted (`red.txt:20-64`). The `mrg.rs` guard-bypass hunk is **not** pinned (B1). (e) `real_run_against_unreachable_client_keeps_exit_1` is a by-design regression guard, green before and after (`red.txt:15,103`).
3. **PASS** — Portuale test file is purely additive (single `@@ -395,3 +395,298 @@` hunk, no existing assertion touched; `preflight_gates` shim returns the same pair). pmtest `69ac735` changes exactly the preflight-only unreachable expectation 1→255 plus the rename/docstring, as owner-authorized.
4. **FAIL** — Behaviour outside the preflight-only entry changed: the shared `print_preflight_report` now prepends per-check lines on the resolve and binpkg paths (N1), and `preflight_only_remote` admits `--pretend` (F1).
5. **PASS** — New exit 255 has a test (d) and the message names the cause (`mrg: client {host} unreachable:`, matched on `PreflightError::Unreachable`, never on message text — `plan.rs:515-531`). Failed-check→1 tested by (b); real-run unreachable→1 by (e); Failed/local→1 unchanged.
6. **FAIL** — `--json` help text (`mrg.rs:140`) disagrees with docs/code (F2); `docs/remote-merge.md:385` "Refused … anywhere else" contradicts the `--status` exemption the tests rely on. "Portage" spelled correctly; no backlog numbers in added `.rs` comments (`grep` clean).
7. **FAIL** — `preflight_json` has 4 parameters (F4). No new `let _ =`/`unwrap`/`expect`/`panic!` in production (grep of added non-test lines is empty); no regex added. `PrintPreflightReportArgs` is used for the 6-field report call (good).
8. **FAIL (disagreements listed)** — (i) `mrg.rs:140` help vs `docs/remote-merge.md:385`/code (F2); (ii) docs scope per-check lines to the preflight-only run while the code prints them on all three paths (N1); (iii) docs "refused anywhere else" vs the `--status` (and now `--pretend`) admission (F1/F2). Code was followed where the two diverged.

Item #1024 additions:
- "text output byte-identical for the ok and failure summary lines": **PASS** — the summary literals are unchanged (`preflight.rs:517-524`); the new lines are prepended, and pmtest pins the `>>> Remote preflight 127.0.0.1: ok` substring (`test_portuale.py:763,789`). The failure header is preserved by inspection (not byte-asserted).
- "no change to the exit code of a real install run": **PASS** — pinned by `real_run_against_unreachable_client_keeps_exit_1`; `run_remote_resolve` still returns 1 on any error (`plan.rs:86-89`).
- "JSON has a stable key order and escapes detail strings": **FAIL** — F3.

Additional evidence I ran (read-only): `python3 LLM/tools/fact_coverage.py HEAD crates/portuale/src/remote/{preflight,plan}.rs crates/portuale/src/mrg.rs` → `0 facts not found`, exit 0; `python3 LLM/tools/code_notes_index.py` → exit 0, no output; `git status --short` in pmtest → clean; the portuale test diff is additive only.

**Spec-compliance verdict:** FAIL — the four behaviours and docs are implemented and red→green, but the `mrg.rs` guard bypass is untested (B1), the predicate is over-broad (F1), the help text is stale (F2), and the JSON key-order/escaping acceptance line is untested (F3).

**Task-quality verdict:** CHANGES_REQUIRED

LLM/evidence/02.1022-1028/1024/review-1.md
