# Fix round 1 (IMPL-A) — 2026-12-09

Branch: `backlog/1022-1028-ponte`. Only file edited:
`crates/portuale/src/remote/tests/list_installed.rs` (plus this report).

## Raw outputs, in run order

### 1. `sh LLM/tools/check-work-space.sh`

```
mount         total     free    use threshold
/tmp          62.8G    60.1G    95% ok
/var/tmp      48.0G    48.0G    99% ok

inodes (sanity floor 200000; the run-size guard is --require-inodes):
mount           total       free    use threshold
/tmp          1048576     904914    86% ok
/var/tmp   10737418240 10737418229    99% ok
exit=0
```

### 2. `cargo build --release` (after the test-file edits; test-only change, binary stays fresh)

```
Finished `release` profile [optimized] target(s) in 0.12s
```

### 3. `cargo test --release -p portuale list_installed` (F1 rewritten + F2 new, first run on current tree)

```
   Compiling portuale v300.83.0 (/home/vivo/repo/PORTUALE/portuale/crates/portuale)
    Finished `release` profile [optimized] target(s) in 48.30s
     Running unittests src/lib.rs (target/release/deps/portuale-2c8ccba7843b9c6f)

running 12 tests
test remote::tests::list_installed::remote_list_installed_with_an_action_is_refused ... ok
test remote::tests::list_installed::list_installed_pulls_the_client_tree_once_and_reads_the_server_tree_directly ... ok
test remote::tests::list_installed::remote_list_installed_with_an_atom_is_refused ... ok
test remote::tests::list_installed::remote_list_installed_with_remote_binpkg_is_refused ... ok
test remote::tests::list_installed::remote_list_installed_unreadable_client_tree_exits_one ... ok
test remote::tests::list_installed::remote_list_installed_empty_client_prints_empty_array ... ok
test remote::tests::list_installed::remote_list_installed_missing_slot_defaults_to_zero ... ok
test remote::tests::list_installed::remote_list_installed_installs_no_client_binary ... ok
test remote::tests::list_installed::remote_list_installed_missing_repository_is_null ... ok
test remote::tests::list_installed::remote_list_installed_bad_build_time_is_null ... ok
test remote::tests::list_installed::remote_list_installed_prints_sorted_json_array ... ok
test remote::tests::list_installed::remote_list_installed_reads_a_server_side_vdb_tree ... ok

test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 1583 filtered out; finished in 0.02s

     Running unittests src/main.rs (target/release/deps/portuale-03f5e3921073edea)

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

(The 0.02s module time matches phase-C `green.txt`, which also reports
`11 passed ... finished in 0.02s` for this module: local-transport runs are fast.)

### 4. Manual probe proving the F2 assertion is non-vacuous (real binary, scratch roots)

```
$ ./target/release/portuale mrg --remote-hostname localtest --remote-transport local \
    --remote-root $T/root --remote-workdir $T/work --remote-list-installed \
    --remote-vdb client:/nonexistent
mrg: pulling /nonexistent from localtest failed (exit 2)
exit=1
```

stderr names `/nonexistent`, exit code is 1: exactly what the new test asserts.

### 5. `cargo fmt --check`

```
(no output)
fmt_exit=0
```

### 6. `cargo test --release -p portuale-agent-proto mrg` (full re-run, untruncated)

```
    Finished `release` profile [optimized] target(s) in 0.04s
     Running unittests src/lib.rs (target/release/deps/portuale_agent_proto-79026ab8e4ab8add)

running 22 tests
test tests::mrg::mrg_refuses_a_hostname_with_a_leading_dash ... ok
test tests::mrg::mrg_accepts_remote_list_installed_without_getbinpkgonly ... ok
test tests::mrg::mrg_refuses_a_non_numeric_uint ... ok
test tests::mrg::mrg_options_are_the_pinned_set ... ok
test tests::mrg::mrg_refuses_a_hostname_with_shell_syntax ... ok
test tests::mrg::mrg_refuses_a_choice_outside_the_closed_set ... ok
test tests::mrg::mrg_refuses_a_path_positional ... ok
test tests::mrg::mrg_refuses_a_placement_outside_server_or_client ... ok
test tests::mrg::mrg_refuses_a_port_outside_1_to_65535 ... ok
test tests::mrg::mrg_refuses_a_relative_key_file ... ok
test tests::mrg::mrg_refuses_a_relative_path_for_an_abs_path_option ... ok
test tests::mrg::mrg_refuses_a_user_typed_word_that_changes_the_command ... ok
test tests::mrg::mrg_refuses_a_run_without_getbinpkgonly ... ok
test tests::mrg::mrg_refuses_a_vdb_placement_outside_server_or_client ... ok
test tests::mrg::mrg_refuses_an_option_without_its_value ... ok
test tests::mrg::mrg_refuses_an_unknown_option ... ok
test tests::mrg::mrg_refuses_remote_list_installed_with_an_action ... ok
test tests::mrg::mrg_refuses_remote_list_installed_with_an_atom ... ok
test tests::mrg::mrg_refuses_remote_list_installed_with_remote_binpkg ... ok
test tests::mrg::mrg_refuses_remote_list_installed_without_a_hostname ... ok
test tests::mrg::mrg_accepts_a_complete_remote_run ... ok
test tests::mrg::mrg_refuses_remote_options_without_a_hostname ... ok

test result: ok. 22 passed; 0 failed; 0 ignored; 0 measured; 42 filtered out; finished in 0.00s

     Running tests/framing.rs (target/release/deps/framing-efd688e930f955d6)

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.00s

     Running tests/roundtrip.rs (target/release/deps/roundtrip-14bd60f52bf1e267)

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 14 filtered out; finished in 0.00s
```

### 7. `cargo test --release -p portuale-agent mrg` (real-agent runner test; full log)

```
    Finished `release` profile [optimized] target(s) in 0.08s
     Running unittests src/lib.rs (target/release/deps/portuale_agent-16be61cfc8e0f7c0)

running 1 test
test auth::tests::refuses_an_mrg_program_outside_the_trusted_bin_directory ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 61 filtered out; finished in 0.00s

     Running unittests src/main.rs (target/release/deps/portuale_agent-16be61cfc8e0f7c0)

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
...
     Running tests/runner.rs (target/release/deps/runner-f7fe95a75171c98c)

running 1 test
test mrg_local_transport_job_runs_to_exit_zero ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 33 filtered out; finished in 0.28s
...
(all remaining binaries: 0 matched, ok)
```

### 8. `cargo clippy --release --all-targets` + warning count

```
    Blocking waiting for file lock on package cache
    Checking portuale v300.83.0 (/home/vivo/repo/PORTUALE/portuale/crates/portuale)
    Finished `release` profile [optimized] target(s) in 11.24s
CLIPPY_DONE
```

`grep -cE '^(warning|error)' /tmp/p1025-f1-clippy.log` prints `0`: zero warnings.

### 9. Final `cargo build --release` + forbidden-pattern grep on the edited file

```
Finished `release` profile [optimized] target(s) in 0.11s
```

`grep -nE '#[0-9]{3,}|let _ = ' crates/portuale/src/remote/tests/list_installed.rs`
prints nothing (exit 1): no backlog numbers, no `let _ =` silencing.
(`git diff` shows nothing for this file because it is still untracked, as in
review-1 B1 evidence; the change hunks are quoted in the REPORT below.)

## Changed hunks (`crates/portuale/src/remote/tests/list_installed.rs`)

B1, line ~375:

```rust
/// Portage has no remote mode; the entry's read-only contract.
```

B1, lines ~408-409:

```rust
/// Portage has no remote mode; the entry's one-round-trip demand, the
/// pull is `remote/ssh.rs` (`pull_dir`).
```

F1, in `list_installed_pulls_the_client_tree_once_and_reads_the_server_tree_directly`:

```rust
    let _list = load_installed_list(&ctx, None).expect("the client tree loads");
```

```rust
    let _list = load_installed_list(&ctx, None).expect("the server tree loads");
```

(`PLACED_CONFIG_ENV_LOCK` guard kept; `ConfigPlacement::Server` switch kept;
assertions `1` / `0` `pull_dir` spawns unchanged.)

F2, appended test:

```rust
/// A failed client-tree read exits 1 with the cause on stderr.
/// Portage has no remote mode; the exit-1 arm is `remote/plan.rs`
/// (`run_list_installed`).
#[test]
fn remote_list_installed_unreadable_client_tree_exits_one() {
    let tree = ListTree::fresh("unreadable");
    let output = list_run(&tree, &["--remote-vdb", "client:/nonexistent"]);
    ...
    assert_eq!(output.status.code(), Some(1), ...);
    assert!(stderr.contains("/nonexistent"), ...);
}
```

No production file touched. No existing test expectation changed.

# REPORT

- **B1 (BLOCK): fixed by change.** Both doc comments reworded (`the #1025
  entry` -> `the entry's read-only contract`; `the one-round-trip demand is
  the #1025` -> `the entry's one-round-trip demand`). History already lives in
  `LLM/code-notes/` (untouched). Forbidden-pattern grep on the file is clean.
- **F1 (FIX): already-covered, with evidence.** The rewritten test calls
  `load_installed_list(&ctx, None)` for both placements and asserts 1
  `pull_dir` spawn (client) / 0 (server). First run on the current tree:
  PASS (`list_installed_... ... ok`, 12/12 module green). No production change
  was needed or made; the code already pulls exactly once
  (`binpkg_flow.rs:196-218` via `pull_dir`), so this is recorded as an
  already-covered pass, like the F1 case in #1022. Not a test-first FAIL
  because the task explicitly expects a pass here; no failure was invented.
- **F2 (FIX): already-covered, with evidence.** New test
  `remote_list_installed_unreadable_client_tree_exits_one` fails the read
  with `--remote-vdb=client:/nonexistent` and asserts exit 1 plus the cause on
  stderr. First run on the current tree: PASS. The `run_list_installed` `Err`
  arm (`plan.rs:58-61`) already prints the message and returns
  `ExitCode::from(1)`. Non-vacuity evidence: the manual probe above shows the
  real binary exiting 1 with
  `mrg: pulling /nonexistent from localtest failed (exit 2)` on stderr, so the
  assertions pin real behaviour; no red-then-green discrepancy was found, so no
  failure was invented.
- **NOTE 1-4:** no fix needed (reviewer-confirmed); nothing changed for them.
- **Commands:** `cargo fmt --check` clean, `cargo clippy --release
  --all-targets` zero warnings, `cargo build --release` fresh, full
  `list_installed` module 12/12, agent-proto `mrg` 22/22, agent `mrg`
  (incl. `mrg_local_transport_job_runs_to_exit_zero`) green. Full workspace
  suite not run (manager runs Gate G).

## OWNER QUESTION

None. No other file needs a change for these three findings.
