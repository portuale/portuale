# fix-2 (IMPL-A): doc-precision micro-round for review-2 N1/N2/N3

Date: 2026-12-08. Branch `backlog/1022-1028-ponte` in both repos (work done in
`portuale/` only; pmtest untouched). Documentation-only round: no production
or test code changed.

## Raw outputs, in run order

### 1. Branch, tree, date, workspace

```
$ git branch --show-current && git status --short | head -n 20; echo ---; date +%F; echo ---; sh LLM/tools/check-work-space.sh; echo "workspace-exit:$?"
backlog/1022-1028-ponte
 M Cargo.lock
 M LLM/code-notes/portuale/mrg.md
 M LLM/code-notes/portuale/remote/plan.md
 M LLM/code-notes/portuale/remote/preflight.md
 M crates/portuale/Cargo.toml
 M crates/portuale/src/mrg.rs
 M crates/portuale/src/remote/plan.rs
 M crates/portuale/src/remote/preflight.rs
 M crates/portuale/src/remote/tests/preflight.rs
 M docs/remote-merge.md
?? LLM/evidence/02.1022-1028/1024/
---
2026-12-08
---
mount         total     free    use threshold
/tmp          62.8G    62.5G    99% ok
/var/tmp      48.0G    48.0G    99% ok

inodes (sanity floor 200000; the run-size guard is --require-inodes):
mount           total       free    use threshold
/tmp          1048576     985290    93% ok
/var/tmp   10737418240 10737418229    99% ok
workspace-exit:0
```

(The `M` entries above the fix-2 hunks are the uncommitted rounds-1 work;
fix-2 adds one-line hunks to `mrg.rs`, `docs/remote-merge.md`,
`LLM/code-notes/portuale/mrg.md` only.)

### 2. `cargo fmt --check`

```
$ cargo fmt --check 2>&1 | tee /var/tmp/ponte-1024-f2/fmt.log; echo "fmt-exit:${PIPESTATUS[0]}"
fmt-exit:0
```

(empty log, exit 0)

### 3. `cargo build --release`

```
$ cargo build --release 2>&1; echo "build-exit:$?"
   Compiling portuale v300.83.0 (/home/vivo/repo/PORTUALE/portuale/crates/portuale)
   Compiling sestante v300.83.0 (/home/vivo/repo/PORTUALE/portuale/crates/sestante)
    Finished `release` profile [optimized] target(s) in 47.52s
build-exit:0
```

### 4. Help test + preflight test module

```
$ cargo test --release -p portuale help_is_ok 2>&1; echo "help-exit:$?"; cargo test --release -p portuale remote::tests::preflight 2>&1; echo "preflight-exit:$?"
   Compiling portuale v300.83.0 (/home/vivo/repo/PORTUALE/portuale/crates/portuale)
    Finished `release` profile [optimized] target(s) in 51.94s
     Running unittests src/lib.rs (target/release/deps/portuale-2c8ccba7843b9c6f)

running 1 test
test mrg::tests::help_is_ok ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1582 filtered out; finished in 0.00s

     Running unittests src/main.rs (target/release/deps/portuale-0518b00b9a063e3b)

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 1582 filtered out; finished in 0.00s

help-exit:0
    Finished `release` profile [optimized] target(s) in 0.09s
     Running unittests src/lib.rs (target/release/deps/portuale-2c8ccba7843b9c6f)

running 13 tests
test remote::tests::preflight::clock_gate_bounds_skew_and_disables_at_zero ... ok
test remote::tests::preflight::preflight_gates_catch_old_bash_missing_tools_and_roots ... ok
test remote::tests::preflight::the_clock_skew_line_differs_only_in_the_value_between_the_modes ... ok
test remote::tests::preflight::preflight_json_escapes_quotes_and_backslashes ... ok
test remote::tests::preflight::preflight_script_reports_candidates_dirs_and_uname ... ok
test remote::tests::preflight::preflight_failing_check_prints_fail_and_exits_1 ... ok
test remote::tests::preflight::preflight_ok_prints_one_line_per_check_before_the_ok_line ... ok
test remote::tests::preflight::preflight_json_prints_one_object_and_nothing_else ... ok
test remote::tests::preflight::unpack_script_rejects_a_truncated_bundle ... ok
test remote::tests::preflight::unpack_then_merge_preserves_special_mode_bits ... ok
test remote::tests::preflight::real_run_against_unreachable_client_keeps_exit_1 ... ok
test remote::tests::preflight::remote_merge_masks_image_and_lands_aux_files_in_vdb ... ok
test remote::tests::preflight::preflight_unreachable_client_exits_255_with_json_flag ... ok

test result: ok. 13 passed; 0 failed; 0 ignored; 0 measured; 1570 filtered out; finished in 0.00s

     Running unittests src/main.rs (target/release/deps/portuale-0518b00b9a063e3b)

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

preflight-exit:0
```

### 5. `python3 LLM/tools/code_notes_index.py`

```
$ python3 LLM/tools/code_notes_index.py 2>&1; echo "notes-exit:$?"
notes-exit:0
```

(no output, exit 0)

### 6. `mrg --help` (new `--json` text)

```
$ ./target/release/portuale mrg --help 2>&1 | grep -A2 -- '--json'
      --json
          with --check-world: one JSON object per finding, then a summary; with --plan-world: the
          plan as an emerge --json document; with the preflight-only remote run (no atoms, no
          --remote-binpkg, no --pretend): the preflight report as one JSON object; refused anywhere
          else
help-exit:0
```

## Diff of this round (on top of the uncommitted rounds-1 work)

- `crates/portuale/src/mrg.rs`: `--json` help parenthetical now reads
  `(no atoms, no --remote-binpkg, no --pretend)`.
- `docs/remote-merge.md`: `--json` option row now reads
  `(no atoms, no --remote-binpkg, no --pretend)` and ends
  `Refused without --check-world/--plan-world anywhere else except with --status.`;
  the Preflight-report section gains one sentence after the per-gate scope
  sentence: `A failing client-binary gate reports only through the failure
  summary, with no matching per-gate fail line.`
- `LLM/code-notes/portuale/mrg.md`: `preflight_only_remote` note now reads
  `(hostname, no atoms, no --remote-binpkg, no --pretend)`.

## REPORT

- **N2 — CLOSED by one clause in three places.** Help string
  (`crates/portuale/src/mrg.rs`, `--json` entry): parenthetical now
  `(no atoms, no --remote-binpkg, no --pretend)`; shown live by
  `mrg --help` (§6 above) with `help_is_ok` green (exit 0, 1 passed).
  Docs row (`docs/remote-merge.md` §10 option table): same parenthetical.
  Code note (`LLM/code-notes/portuale/mrg.md`, `## fn run`):
  ``preflight_only_remote`` `(hostname, no atoms, no --remote-binpkg,
  no --pretend)`; index script re-run, exit 0. No code touched.
- **N3 — CLOSED by one clause in the docs row.** The `--json` row now ends
  `… anywhere else except with --status.`, documenting the pre-existing
  `--status` exemption of the `json && !status && !preflight_only_remote`
  guard. Guard unchanged, as ordered. Help string deliberately left as
  `refused anywhere else` (round scope: `mrg.rs` was N2-only, one string).
- **N1 — CLOSED by one docs sentence.** Next to the round-1 scope sentence
  (`Every remote run prints one … line per gate on stdout … before the
  final summary.`), the Preflight-report section now states: `A failing
  client-binary gate reports only through the failure summary, with no
  matching per-gate fail line.` No synthetic checks added, as decided.
- Preflight module stays **13 green**; `cargo fmt --check` exit 0;
  `cargo build --release` exit 0. Clippy/workspace suite not run (manager
  runs Gate G); pmtest untouched.

### OWNER QUESTION

None. No NOTE needed code; nothing outside the three listed files was touched.
