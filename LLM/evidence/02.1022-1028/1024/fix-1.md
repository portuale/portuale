# Item 3 #1024, phase F round 1 (fix round, IMPL-A) — 2026-12-08

Branch: `backlog/1022-1028-ponte`. No commits, no pmtest changes, no stash/reset used.

## Raw outputs, in run order

### 1. `sh LLM/tools/check-work-space.sh` → exit 0

```
mount         total     free    use threshold
/tmp          62.8G    62.5G    99% ok
/var/tmp      48.0G    48.0G    99% ok

inodes (sanity floor 200000; the run-size guard is --require-inodes):
mount           total       free    use threshold
/tmp          1048576     996330    95% ok
/var/tmp   10737418240 10737418229    99% ok
exit=0
```

### 2. Code edits applied (mrg.rs F1+F2, preflight.rs F4, plan.rs call site, tests B1/F3/N4, docs N1+N2, code note)

`cargo build --release` →

```
   Compiling portuale v300.83.0 (/home/vivo/repo/PORTUALE/portuale/crates/portuale)
   Compiling sestante v300.83.0 (/home/vivo/repo/PORTUALE/portuale/crates/sestante)
    Finished `release` profile [optimized] target(s) in 49.36s
```

### 3. `cargo test --release -p portuale remote::tests::preflight` (first green, bare `--json`) → 13 passed

```
running 13 tests
test remote::tests::preflight::clock_gate_bounds_skew_and_disables_at_zero ... ok
test remote::tests::preflight::preflight_gates_catch_old_bash_missing_tools_and_roots ... ok
test remote::tests::preflight::preflight_json_escapes_quotes_and_backslashes ... ok
test remote::tests::preflight::the_clock_skew_line_differs_only_in_the_value_between_the_modes ... ok
test remote::tests::preflight::preflight_script_reports_candidates_dirs_and_uname ... ok
test remote::tests::preflight::preflight_ok_prints_one_line_per_check_before_the_ok_line ... ok
test remote::tests::preflight::preflight_json_prints_one_object_and_nothing_else ... ok
test remote::tests::preflight::preflight_failing_check_prints_fail_and_exits_1 ... ok
test remote::tests::preflight::unpack_script_rejects_a_truncated_bundle ... ok
test remote::tests::preflight::unpack_then_merge_preserves_special_mode_bits ... ok
test remote::tests::preflight::real_run_against_unreachable_client_keeps_exit_1 ... ok
test remote::tests::preflight::remote_merge_masks_image_and_lands_aux_files_in_vdb ... ok
test remote::tests::preflight::preflight_unreachable_client_exits_255_with_json_flag ... ok

test result: ok. 13 passed; 0 failed; 0 ignored; 0 measured; 1570 filtered out; finished in 0.08s
```

### 4. B1 mutation proof: guard term `&& !preflight_only_remote(&matches)` temporarily removed

(Edit, run, restore — no stash/reset. First attempt passed two test filters as
positionals; cargo rejected it: `error: unexpected argument
'remote::tests::preflight::preflight_unreachable_client_exits_255_with_json_flag'`.
Re-ran with the module filter.)

`cargo build --release` → `warning: portuale (lib) generated 1 warning`
(dead-code `preflight_only_remote`, no longer called), build finished.

`cargo test --release -p portuale remote::tests::preflight` → **2 failed by assertion**:

```
---- remote::tests::preflight::preflight_json_prints_one_object_and_nothing_else stdout ----
thread '...' panicked at crates/portuale/src/remote/tests/preflight.rs:...:
assertion `left == right` failed: passing JSON preflight exits 0:
stdout:

stderr:
mrg: --json needs --check-world or --plan-world

  left: Some(2)
 right: Some(0)

---- remote::tests::preflight::preflight_unreachable_client_exits_255_with_json_flag stdout ----
thread '...' panicked at crates/portuale/src/remote/tests/preflight.rs:671:5:
assertion `left == right` failed: an unreachable client exits 255 with --json:
stdout:

stderr:
mrg: --json needs --check-world or --plan-world

  left: Some(2)
 right: Some(255)

test result: FAILED. 11 passed; 2 failed; 0 ignored; 0 measured; 1570 filtered out; finished in 0.05s
```

The other 11 pass (the new escaping unit test does not touch the guard).
Guard term restored; `git diff` confirms the refusal arm is back with the
F1 `pretend` term; rebuilt clean (no warnings).

### 5. F1 spot check on the real binary

```
$ ./target/release/portuale mrg --remote-hostname localtest --pretend --json
mrg: --json needs --check-world or --plan-world
PRETEND_JSON_EXIT=2
```

`--pretend --json` with a remote hostname is refused again (exit 2), so
`--json` cannot leak into the local emerge codepath.

`mrg --help` now reads (excerpt): `--json document; with the preflight-only
remote run (no atoms, no ...`.

### 6. Green re-run after restore

`cargo test --release -p portuale remote::tests::preflight` → 13 passed, 0 failed.
`cargo test --release -p portuale help_is_ok` → 1 passed (`help_is_ok`), 0 failed.

### 7. `cargo fmt --check` → one nit in the new assertion, fixed

```
Diff in .../remote/tests/preflight.rs:595:
-    let unreachable_pos = stdout
-        .find(",\"unreachable\":")
-        .expect("unreachable key");
+    let unreachable_pos = stdout.find(",\"unreachable\":").expect("unreachable key");
```

Joined the line; re-ran: `FMT_OK`.

### 8. `cargo clippy --release --all-targets` → 0 warnings/errors

`grep -c '^warning\|^error'` printed `0`.

### 9. `python3 LLM/tools/code_notes_index.py` → exit 0, no output (`INDEX_OK`).

`cargo build --release` → `Finished release profile` (rebuilt after restore).

### 10. Final state re-run (post-fmt-fix)

`cargo test --release -p portuale remote::tests::preflight` → 13 passed, 0 failed.
`cargo test --release -p portuale help_is_ok` → 1 passed, 0 failed.

### 11. Forbidden-pattern gate on added Rust lines

`git diff -U0 -- '*.rs' | grep '^+' | grep -v '^+++' | grep -nE '...'`:
- `.unwrap()` hits: all in `remote/tests/preflight.rs` (`#[cfg(test)]`
  helpers and pre-existing assertions) — allowed by Gate G (test-only).
- `let _ =` hit: one, `let _ = std::fs::remove_dir_all(&tmp);` in the
  `unreachable_run` test helper — review round 1 N3 judged this acceptable
  (test-only, matches the file's pre-existing idiom, `TempDir` drops anyway).
- No `#[0-9]{3,}` backlog numbers, no "Real Portage", no `git add -A` in added lines.

# REPORT

Files changed (5, as authorized):
- `crates/portuale/src/mrg.rs` — F1 predicate, F2 help string + option comment.
- `crates/portuale/src/remote/preflight.rs` — F4 `PreflightJsonArgs` + call site.
- `crates/portuale/src/remote/plan.rs` — F4 call site (unreachable JSON arm).
- `crates/portuale/src/remote/tests/preflight.rs` — B1 invocations, F3 assertions +
  new escaping test, N4 `HOME` isolation (2 env lines).
- `docs/remote-merge.md` — N1 scope sentence, N2 warn-only sentence.
- `LLM/code-notes/portuale/remote/preflight.md` — `preflight_json` Args bullet.

Per finding:
- **B1 (BLOCK) — fixed by change + proven by evidence.** Tests (c)
  `preflight_json_prints_one_object_and_nothing_else` and (d)
  `preflight_unreachable_client_exits_255_with_json_flag` now drive bare
  `--json` (no `--status`); comments updated. Mutation proof (§4 above):
  with only the `!preflight_only_remote` guard term removed, both tests fail
  by assertion (exit 2 refusal vs expected 0 / 255); restored → green.
  `preflight_only_remote` is therefore the admission reason, and the
  documented invocation (`mrg --remote-hostname H --json`) is now test-pinned.
  Mechanical reachability is not in doubt: bare `--json` flows through the
  guard → `check_remote` → `run_remote_cli` → `run_remote(&ctx, json)`.
- **F1 — fixed by change.** `preflight_only_remote` gains
  `&& !matches.get_flag("pretend")`. Proven by §5: the built binary refuses
  `mrg --remote-hostname localtest --pretend --json` with exit 2, so `--json`
  no longer leaks into `pretend::run` (`pretend/args.rs` JSON branch).
- **F2 — fixed by change.** `--json` help now names the preflight-only remote
  run (`no atoms, no --remote-binpkg`: one JSON object) and the refusal
  elsewhere. The only `--help` test (`help_is_ok`, exit 0) passes after the
  change; no test pins the string (as the reviewer verified).
- **F3 — fixed by change.** Test (c) asserts raw order
  `{"host":` < `,"ok":` < `,"checks":` < `,"unreachable":` on stdout bytes
  (comment notes `serde_json::Value` keeps no order), and the new unit test
  `preflight_json_escapes_quotes_and_backslashes` feeds a hostname
  `ho"st\x` and a detail with `"`/`\`, asserts the escaped bytes
  (`ho\"st\\x`, `\"5.2\" \\`) in the raw object, and round-trips both back
  through `serde_json`. `serde_json` parsing of the integration stdout is kept
  as before. Test oracle: Portage 3.0.83 (`3rdparty/portage`) has no remote
  mode, so the docstring cites the preflight section of `docs/remote-merge.md`,
  following this item's established convention.
- **F4 — fixed by change.** `preflight_json` now takes one
  `PreflightJsonArgs { hostname, checks, ok, unreachable }` parameter. Both
  call sites updated (`print_preflight_report` with field shorthand,
  `run_remote` unreachable arm with `&[]/false/true`). `ok` stays an explicit
  field: it is underivable from the checks because a warn-only vdb failure
  reads `ok:false` per check while top-level `ok` stays true (recorded in the
  code note). 3 callers checked (`graft`-equivalent grep): no other callers exist.
- **N1 — fixed by docs sentence (manager decision).** The §10 preflight-report
  sentence now reads "Every remote run prints one `mrg:   <name>: ok|fail
  <detail>` line per gate on stdout …" (shared `print_preflight_report` on all
  three paths; additive detail; pmtest substrings unaffected). The §10
  `--json` option-table row is untouched and still accurate.
- **N2 — fixed by docs sentence (manager decision).** Added: "A warn-only gate
  still prints its per-check `fail` line (and `ok:false` for that check under
  `--json`) while the overall report reads ok and the run exits 0." Two-state
  form kept; no new label.
- **N4 (NOTE, optional) — done, zero-risk.** `unreachable_run` and the real-run
  ssh test each set `.env("HOME", <existing tmp dir>)` — one env line each, no
  directory creation needed (the dirs exist). Both ssh tests pass with it
  (included in the 13 green). Connection-refused fails before host-key
  handling, so behaviour is unchanged, only hermetic.
- **N5 (NOTE, optional) — NOT done, left for round 2** (see OWNER QUESTION).

No existing test's expected value was edited or deleted; no test ignored. The
(c)/(d) invocation change is the manager-authorized same-item edit.

## OWNER QUESTION

1. **N5 (binary-gate check entries, `plan.rs:99-108`):** `outcome.failures`
   gets `bin_failures` appended but `outcome.checks` does not, so a failing
   client-binary gate has no matching `fail` per-check line. Appending
   synthetic checks would change the resolve/binpkg stdout shape (extra
   `mrg:   …: fail …` lines), and the right gate names/details are a design
   choice, so per the brief I did not guess. Options: (a) leave as-is
   (summary names the cause, no per-check line); (b) append one
   `tool-floor`-style check per binary failure in a follow-up slice. Which?
2. **Pre-existing `--status` exemption, docs vs code:** the guard still admits
   `--status --json` (pre-existing `!status` term; the §10 option-table row
   says "Refused without `--check-world`/`--plan-world` anywhere else").
   Untouched as out of scope for this round, but round-1 checklist item 8
   flagged it. Should a follow-up document the `--status` exemption (one
   clause in the `--json` row + help), or is `--status --json` itself
   intended for removal?
3. **Code-note staleness I may not touch:** `LLM/code-notes/portuale/mrg.md`
   `## fn run` describes `preflight_only_remote` as "(hostname, no atoms, no
   `--remote-binpkg`)" — still true but now omits the `--pretend` exclusion
   (that file was outside my editable list). May a later round add "no
   `--pretend`" there?
