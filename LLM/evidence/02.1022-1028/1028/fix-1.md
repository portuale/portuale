# #1028 phase F round 1 — fix round (IMPL-B, `opencode-go/deepseek-v4.1-flash`)

Branch: `backlog/1022-1028-ponte`. Base: `d711ec83` + the round-1 work tree.
Runs in order: (1) F3 red with the fallback removed, (2) F2 red with the
`create_dir_all` hunk removed, then the final-tree greens. No
`git add`/`commit`/`push`; no existing test changed.

## Raw — F3 red: `pretend_fetch_reuses_a_verified_final_in_a_read_only_download_dir` with the fallback removed (pre-fix shape)

The dead-code warning is expected only during this mutation: `lock_dir_refuses_lockfile` is intentionally unused here.

```
   Compiling portuale v300.83.0 (/home/vivo/repo/PORTUALE/portuale/crates/portuale)
warning: function `lock_dir_refuses_lockfile` is never used
    --> crates/portuale/src/emerge_getbinpkg.rs:2514:4
     |
2514 | fn lock_dir_refuses_lockfile(error: &str) -> bool {
     |    ^^^^^^^^^^^^^^^^^^^^^^^^^
     |
     = note: `#[warn(dead_code)]` (part of `#[warn(unused)]`) on by default

warning: `portuale` (lib) generated 1 warning
warning: `portuale` (lib test) generated 1 warning (1 duplicate)
    Finished `release` profile [optimized] target(s) in 50.91s
     Running unittests src/lib.rs (target/release/deps/portuale-93464cbe232b9dfe)

running 1 test
test emerge_getbinpkg::tests::pretend_fetch_reuses_a_verified_final_in_a_read_only_download_dir ... FAILED

failures:

---- emerge_getbinpkg::tests::pretend_fetch_reuses_a_verified_final_in_a_read_only_download_dir stdout ----

thread 'emerge_getbinpkg::tests::pretend_fetch_reuses_a_verified_final_in_a_read_only_download_dir' (462840) panicked at crates/portuale/src/emerge_getbinpkg.rs:4403:29:
a read-only download dir reuses its verified final: "/tmp/portuale-td-portuale-getbinpkg-0-462838-1796733863432540243/pkgdir/dev-libs/.pkg-1.0.tbz2.portage_lockfile: Permission denied (os error 13)"
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace


failures:
    emerge_getbinpkg::tests::pretend_fetch_reuses_a_verified_final_in_a_read_only_download_dir

test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.00s

error: test failed, to rerun pass `-p portuale --lib`
```

## Raw — F2 red: `download_and_verify_names_the_uncreatable_destination_directory` with the round-1 `create_dir_all` hunk removed (pre-fix shape)

```
   Compiling portuale v300.83.0 (/home/vivo/repo/PORTUALE/portuale/crates/portuale)
    Finished `release` profile [optimized] target(s) in 50.29s
     Running unittests src/lib.rs (target/release/deps/portuale-93464cbe232b9dfe)

running 1 test
test emerge_getbinpkg::tests::download_and_verify_names_the_uncreatable_destination_directory ... FAILED

failures:

---- emerge_getbinpkg::tests::download_and_verify_names_the_uncreatable_destination_directory stdout ----

thread 'emerge_getbinpkg::tests::download_and_verify_names_the_uncreatable_destination_directory' (465408) panicked at crates/portuale/src/emerge_getbinpkg.rs:4343:9:
the error names the uncreatable directory, got: /tmp/portuale-td-portuale-getbinpkg-0-465406-1796733929633243362/pkgdir/dev-libs/.pkg-1.0.tbz2.portage_lockfile: Not a directory (os error 20)
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace


failures:
    emerge_getbinpkg::tests::download_and_verify_names_the_uncreatable_destination_directory

test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.00s

error: test failed, to rerun pass `-p portuale --lib`
```

## Raw — F2 green (final tree)

```
   Compiling portuale v300.83.0 (/home/vivo/repo/PORTUALE/portuale/crates/portuale)
    Finished `release` profile [optimized] target(s) in 50.34s
     Running unittests src/lib.rs (target/release/deps/portuale-93464cbe232b9dfe)

running 1 test
test emerge_getbinpkg::tests::download_and_verify_names_the_uncreatable_destination_directory ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.00s

     Running unittests src/main.rs (target/release/deps/portuale-60c31935c5f46373)

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

```

## Raw — F3 green (final tree)

```
    Finished `release` profile [optimized] target(s) in 0.09s
     Running unittests src/lib.rs (target/release/deps/portuale-93464cbe232b9dfe)

running 1 test
test emerge_getbinpkg::tests::pretend_fetch_reuses_a_verified_final_in_a_read_only_download_dir ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.00s

     Running unittests src/main.rs (target/release/deps/portuale-60c31935c5f46373)

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

```

## Raw — reuse test `a_second_download_reuses_the_verified_final_instead_of_refetching` (final tree)

```
    Finished `release` profile [optimized] target(s) in 0.09s
     Running unittests src/lib.rs (target/release/deps/portuale-93464cbe232b9dfe)

running 1 test
test remote::tests::two_hosts::a_second_download_reuses_the_verified_final_instead_of_refetching ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.00s

     Running unittests src/main.rs (target/release/deps/portuale-60c31935c5f46373)

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

```

## Raw — the five pinned `.partial` contract tests, one at a time (final tree)

```
$ cargo test --release -p portuale download_and_verify_runs_the_configured_fetchcommand_into_partial
test emerge_getbinpkg::tests::download_and_verify_runs_the_configured_fetchcommand_into_partial ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.00s
$ cargo test --release -p portuale binrepo_fetchcommand_and_resumecommand_override_global_config_and_equal_timestamp_notes_up_to_date
test emerge_getbinpkg::tests::binrepo_fetchcommand_and_resumecommand_override_global_config_and_equal_timestamp_notes_up_to_date ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.01s
$ cargo test --release -p portuale download_and_verify_refuses_a_record_without_size_and_checksum_after_the_fetch
test emerge_getbinpkg::tests::download_and_verify_refuses_a_record_without_size_and_checksum_after_the_fetch ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.01s
$ cargo test --release -p portuale run_merge_plan_refuses_a_remote_binpkg_whose_index_lacks_a_checksum
test emerge_getbinpkg::tests::run_merge_plan_refuses_a_remote_binpkg_whose_index_lacks_a_checksum ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.06s
$ cargo test --release -p portuale remote_binary_verify_failure_aborts_before_anything_merges
test emerge_getbinpkg::tests::remote_binary_verify_failure_aborts_before_anything_merges ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.06s
```

## Raw — S0 pin `two_remote_runs_for_two_hosts_share_one_pkgdir` 20 times (final tree, built binary)

```
### iteration 1
test remote::tests::two_hosts::two_remote_runs_for_two_hosts_share_one_pkgdir ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.57s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
### iteration 2
test remote::tests::two_hosts::two_remote_runs_for_two_hosts_share_one_pkgdir ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.53s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
### iteration 3
test remote::tests::two_hosts::two_remote_runs_for_two_hosts_share_one_pkgdir ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.53s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
### iteration 4
test remote::tests::two_hosts::two_remote_runs_for_two_hosts_share_one_pkgdir ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.53s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
### iteration 5
test remote::tests::two_hosts::two_remote_runs_for_two_hosts_share_one_pkgdir ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.53s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
### iteration 6
test remote::tests::two_hosts::two_remote_runs_for_two_hosts_share_one_pkgdir ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.52s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
### iteration 7
test remote::tests::two_hosts::two_remote_runs_for_two_hosts_share_one_pkgdir ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.53s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
### iteration 8
test remote::tests::two_hosts::two_remote_runs_for_two_hosts_share_one_pkgdir ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.53s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
### iteration 9
test remote::tests::two_hosts::two_remote_runs_for_two_hosts_share_one_pkgdir ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.53s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
### iteration 10
test remote::tests::two_hosts::two_remote_runs_for_two_hosts_share_one_pkgdir ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.53s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
### iteration 11
test remote::tests::two_hosts::two_remote_runs_for_two_hosts_share_one_pkgdir ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.53s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
### iteration 12
test remote::tests::two_hosts::two_remote_runs_for_two_hosts_share_one_pkgdir ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.53s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
### iteration 13
test remote::tests::two_hosts::two_remote_runs_for_two_hosts_share_one_pkgdir ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.53s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
### iteration 14
test remote::tests::two_hosts::two_remote_runs_for_two_hosts_share_one_pkgdir ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.53s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
### iteration 15
test remote::tests::two_hosts::two_remote_runs_for_two_hosts_share_one_pkgdir ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.53s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
### iteration 16
test remote::tests::two_hosts::two_remote_runs_for_two_hosts_share_one_pkgdir ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.53s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
### iteration 17
test remote::tests::two_hosts::two_remote_runs_for_two_hosts_share_one_pkgdir ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.53s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
### iteration 18
test remote::tests::two_hosts::two_remote_runs_for_two_hosts_share_one_pkgdir ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.53s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
### iteration 19
test remote::tests::two_hosts::two_remote_runs_for_two_hosts_share_one_pkgdir ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.53s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
### iteration 20
test remote::tests::two_hosts::two_remote_runs_for_two_hosts_share_one_pkgdir ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1576 filtered out; finished in 0.53s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

Summary: 20/20 iterations report `ok. 1 passed; 0 failed`; 0 `FAILED` lines.

## Raw — `cargo fmt --check` (final tree)

```
(no output)
```
Exit code 0.

## Raw — `cargo clippy --release --all-targets` (final tree)

```
    Checking portuale v300.83.0 (/home/vivo/repo/PORTUALE/portuale/crates/portuale)
    Checking sestante v300.83.0 (/home/vivo/repo/PORTUALE/portuale/crates/sestante)
    Finished `release` profile [optimized] target(s) in 12.47s
```
Count of `^warning|^error` lines: 0.

## Raw — `cargo build --release` (final tree)

```
   Compiling portuale v300.83.0 (/home/vivo/repo/PORTUALE/portuale/crates/portuale)
   Compiling sestante v300.83.0 (/home/vivo/repo/PORTUALE/portuale/crates/sestante)
    Finished `release` profile [optimized] target(s) in 46.26s
```

## Raw — extra: the whole `emerge_getbinpkg::tests` module (final tree)

```
test result: ok. 68 passed; 0 failed; 0 ignored; 0 measured; 1509 filtered out; finished in 1.08s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

# REPORT

## F1 (FIX) forbidden word "real" — fixed by change
`crates/portuale/src/remote/tests/two_hosts.rs`: the `run_host` doc comment now reads
`/// Spawn one \`mrg\` subprocess run for \`host\`, ...`. `grep -n real crates/portuale/src/remote/tests/two_hosts.rs` returns nothing, and `git diff -U0 -- '*.rs' | grep '^+' | grep -inw real` is empty.

## F2 (FIX) unpinned `create_dir_all` / lock `Err` — fixed by a test (production unchanged)
New test `download_and_verify_names_the_uncreatable_destination_directory`
(`crates/portuale/src/emerge_getbinpkg.rs`, `#[cfg(test)]`). A regular file stands where
the destination parent must be created, so `create_dir_all` fails even as root (ENOTDIR);
the test asserts the error starts with `"<parent>: "` and never names a `.portage_lockfile`.
Red evidence: with the round-1 `create_dir_all` hunk removed the same test fails by
assertion (`...dev-libs/.pkg-1.0.tbz2.portage_lockfile: Not a directory (os error 20)`),
proving the test pins the round-1 message; restored, it is green. Portage grounding:
`lib/portage/dbapi/bintree.py`, `gettbz2` (allocated path before the download) and
`lib/_emerge/BinpkgFetcher.py` (`ensure_dirs` before `distlock`).

## F3 (FIX) reuse now needs write permission — fixed by change + test + code note
`fetch_remote_binpkg_for_pretend`: `acquire_new_lockfile` is matched; an `EACCES` lock
error (read-only destination directory) falls back to lock-free verified reuse and only
then (`lock_dir_refuses_lockfile`, matching the trailing `(os error 13)` marker, not every
lock error, so a genuinely broken lock still surfaces and is returned). Normal lock
success keeps the existing lock-across-fetch/verify/rename. The new test
`pretend_fetch_reuses_a_verified_final_in_a_read_only_download_dir` (destination dir mode
0555, verified final, binhost source removed) fails pre-fix with
`...portage_lockfile: Permission denied (os error 13)` and passes post-fix. Decision
recorded in `LLM/code-notes/portuale/emerge_getbinpkg.md` under
`## fn fetch_remote_binpkg_for_pretend`; `python3 LLM/tools/code_notes_index.py` exits 0
with no index change.

## Notes
- N1: no action (replacement test kept). N3: no action. N2 and N4 are manager-owned
  (atomic `Packages` cache write; #1028 backlog stamp).
- Checklist item 5 (error paths have tests) and item 6 (docs discipline) are now satisfied.
- Files changed: `crates/portuale/src/emerge_getbinpkg.rs` (F3 fallback + helper + doc
  sentence + two tests), `crates/portuale/src/remote/tests/two_hosts.rs` (F1 rephrase),
  `LLM/code-notes/portuale/emerge_getbinpkg.md` (F3 decision).
- Added `.rs` lines contain no backlog numbers and no `let _ =`; the 14 `unwrap()` hits are
  all inside the new `#[cfg(test)]` tests.
- Full workspace suite not run (manager runs Gate G), per the brief.

OWNER QUESTION: none.

Status: DONE
