BLOCK: 0
FIX: 0
NOTE: 5

## Findings

### N1 (NOTE) The two gate refusals report the first argv word, not the offending remote option
- Where: `crates/portuale-agent-proto/src/validate.rs:776-790`; pinned at `crates/portuale-agent-proto/src/tests/mrg.rs:448-457`
- What is wrong: `needs --getbinpkgonly` and `needs --remote-hostname` build `InvalidArg { index: 0, token: args.first() }`, so a job such as `--getbinpkgonly --remote-port 22` names `--getbinpkgonly` instead of the `--remote-port` that needed a host name; the runtime names the offender (`crates/portuale/src/remote/mod.rs:295-297`).
- Evidence: read of `validate.rs:776-790`; `mrg_refuses_remote_options_without_a_hostname` asserts `token: "--getbinpkgonly"`, matching the current shape. This is the round-1 N3, carried unchanged by manager decision.
- How to fix: optionally report the first `other_remote` option's index/token; otherwise keep the pinned shape. No code is required for #1022 to close.

### N2 (NOTE) `--getbinpkgonly`-required blocks a preflight-only job; #1025 S0 input
- Where: `crates/portuale-agent-proto/src/validate.rs:776-786`
- What is wrong: a preflight-only `mrg --remote-hostname H` (no atoms, no `--remote-binpkg`) carries no `--getbinpkgonly` and is refused. This is the owner decision, recorded as #1025 S0 input; it is outside this diff.
- Evidence: `git diff --stat` lists only the 7 #1022 files — no change under `crates/portuale/src/remote/` or `remote/binpkg_flow.rs`; `validate_mrg` requires the flag unconditionally. Round-1 N4, carried.
- How to fix: resolve in #1025's scope; do not touch here.

### N3 (NOTE) `docs/remote-merge.md` still advertises two `mrg` options that do not exist
- Where: `docs/remote-merge.md:285`, `:368`, `:376` (also `:461`, `:546`)
- What is wrong: `--remote-keep-workdir` and `--remote-jobs` are documented, but `mrg` does not implement them and the class correctly refuses them. The doc/code disagreement remains in the tree; it is not #1022's file scope.
- Evidence: `grep -n 'remote-keep-workdir\|remote-jobs' docs/remote-merge.md`; `mrg_options_are_the_pinned_set` (`tests/mrg.rs:428-439`) refuses both. Round-1 N6, carried.
- How to fix: a separate docs entry; never admit the phantoms.

### N4 (NOTE) The threat-model text says `--remote-portuale-binary` ships "any file", but the code ships only an ELF
- Where: `docs/portuale-agent-network.md:54`, `:136-137`, `:477`
- What is wrong: "ships any file the agent user can read … receives a copy of it" overstates the capability. `server_bin_info` refuses a file without the ELF magic (`crates/portuale/src/remote/client_binary.rs:50`) and errors on a bad ELF encoding (`:53-56`) before the digest and machine are computed (`:68-86`); only a readable ELF is ever shipped. The risk is overstated (safe direction), but the owner reads this text.
- Evidence: read of `client_binary.rs:44-93` and the three doc lines.
- How to fix: say "any ELF binary the agent user can read" in the three places (one word each).

### N5 (NOTE) The `MrgValue::User` value kind has no refusal test (and neither has the inline-empty `Loose` path)
- Where: `crates/portuale-agent-proto/src/validate.rs:831` (`MrgValue::User`), `:842` (`MrgValue::Loose`); `crates/portuale-agent-proto/src/tests/mrg.rs`
- What is wrong: `--remote-user=` (inline empty) and `--remote-user=a b` (whitespace) are correctly refused, but no test pins either; `--remote-user` appears only in `GOOD`, `PINNED`, `mrg_value` and the typed-word test. Behaviour is right; coverage only. The backlog's named kinds do not include the ssh user, so this is optional.
- Evidence: `grep -n 'remote-user' tests/mrg.rs` shows no refusal case; read of `validate.rs:831`.
- How to fix: add one refused case (e.g. `--remote-user=` refused at the value word) to an existing kind test if the manager wants S1's "one refusal test per kind" complete.

## Checklist

1. Every acceptance line of the backlog entry has a test, and the test names it — **PASS**. Class `mrg`/`portuale mrg`: `mrg_accepts_a_complete_remote_run` + auth `refuses_an_mrg_program_outside_the_trusted_bin_directory` (one word) + runner `mrg_local_transport_job_runs_to_exit_zero` (two word). Table: `mrg_options_are_the_pinned_set`. `--getbinpkgonly`: `mrg_refuses_a_run_without_getbinpkgonly`. `user_extra`: `mrg_refuses_a_user_typed_word_that_changes_the_command`. Host name: `mrg_refuses_a_hostname_with_shell_syntax`, `..._leading_dash`. Port: `..._port_outside_1_to_65535`. Abs path: `..._relative_key_file`, `..._relative_path_for_an_abs_path_option` (portuale-binary/dir/workdir). Placement: `..._placement_outside_server_or_client`, `..._vdb_placement_outside_server_or_client`. Free-text ssh-args: `GOOD` + `mrg_value` in the pinned set. The five F1 tests passed on the first run; the record in `fix-1.md §1` is honest, and each targets a distinct `check_mrg_value` branch (see item 2), so "fixed by tests" is satisfied.
2. Each new test fails when the production change is removed — **PASS**. The N2 test was red-proven by assertion (`fix-1.md §1`: `-oProxyCommand=curl should have been refused`). The F2 auth test fails if `at("mrg")` is removed, because `split_program` then refuses `/usr/bin/mrg`. Each F1 test is branch-sensitive: `MrgValue::Port => true` flips the port test, `Choice => true` flips the choice test, `value.starts_with('/') => true` flips the abs-path test, a `Placement` that accepts any prefix flips the placement tests, and dropping the `None => missing value` arm changes the token/index. A whole-`validate.rs` revert makes them fail to compile rather than by assertion, so Gate M should be proved per branch (e.g. mutate `Port`) for the record.
3. No existing test changed its expectation — **PASS**. `git diff --numstat` shows additions only on test files (`tests/mod.rs` +1/0, `runner.rs` +112/0, `auth.rs` +29/0); the four deletions in `validate.rs` are the two extended `match` arms.
4. No behaviour outside the entry changed — **PASS**. Hunks are the `mrg` class, `split_program`, the docs section and cross-references, the notes and the tests only.
5. Error paths: each new `Err` has a test and a clear message naming the cause — **PASS** with N5. `not allowed for this job`, `needs --getbinpkgonly`, `needs --remote-hostname`, `missing value`, `changes the command` and `path argument not allowed` are all pinned.
6. Comments and docs: no backlog numbers in `.rs`, "Portage" spelled right, table and docs agree — **PASS**. `grep '// Portage:' validate.rs` is empty (F3 closed); the only `#NNN` on added lines is the code-note heading; `mrg` is in the rule list and the threat-model cross-references resolve (`docs:54`, `:118-143`, `:473-478`). Per-test docstrings repeat the module-level oracle sentence; harmless.
7. Existing conventions: `*Args` for >3 params, no `let _ =`, no new production `unwrap`, regexes once — **PASS**. `MrgValueArgs` (`validate.rs:810`) is built at the one call site (`:764-769`) and `check_mrg_value` takes one argument (`:822`); `git diff` added no `let _ =`, no production `.unwrap()` (the runner `.unwrap()`s are test code) and no regex.
8. "Documentation disagrees → follow code", every disagreement listed — **PASS** with N3 (the `remote-merge.md` phantoms, correctly not admitted) and the owner narrowing of the entry's "options of the mrg.rs table" to `remote_*` + `--getbinpkgonly`.

Item additions:
- "No word reaches `Command::new` without being in the table" — **PASS**. `validate_mrg` permits only `MRG_OPTIONS` rows, `split_program` only `<bin>/mrg`/`<bin>/portuale mrg`, and a bare local `mrg --getbinpkgonly` is no wider than the already-admitted `emerge --getbinpkgonly` (`ALLOWED`, `validate.rs:76-79`).
- "The refusal messages name the word and the reason like `emerge`" — **PASS** with N1 on the gate token.
- "The pinned set test lists every long name" — **PASS**. `PINNED` is 22 rows in `mrg.rs::OPTIONS` order (21 `remote_*` + `--getbinpkgonly`, verified against `mrg.rs:491,894-1094`); an added long breaks `rule_options("mrg")` equality, a removed one breaks the accept loop; both phantoms are refused.
- "No new `JobClass` arm is a `_ =>` catch-all" — **PASS**. `rule_name`, `class_actions` and `check_positional` bind `Mrg` explicitly; `grep JobClass:: crates/` shows no other production match site.

Extra checks asked for: F2's location is answered by the diff — `crates/portuale-agent/src/auth.rs` has `#[cfg(test)] mod tests`, the new test is at `:620-643`, and nothing was placed in the proto crate. N2 was red-proven and now passes (`tests/mrg.rs:593-616`; `validate.rs:855-857`). N5 is accurate: the code note now cites `--remote-portuale-dir` only and names the entry's stricter rule for key-file/binary/workdir; `python3 LLM/tools/code_notes_index.py --check` prints "up to date", and `fact_coverage.py HEAD crates/portuale-agent-proto/src/validate.rs` prints "0 facts not found". The allowlist file still accepts a single-word `mrg` rule through `RULES`/`rule_options` (`allowlist_file.rs:150-162`) with no change needed. N4 is confirmed out of this diff. Two-repo boundary: `../pmtest` `git status --short` is empty; the only untracked files are the expected evidence dir and the new `tests/mrg.rs`.

Commands re-run on this tree: `cargo test --release -p portuale-agent-proto mrg` → 17 passed, 0 failed; `cargo test --release -p portuale-agent --lib auth` → 20 passed (incl. `refuses_an_mrg_program_outside_the_trusted_bin_directory`); `cargo test --release -p portuale-agent --test runner mrg` → 1 passed; `cargo fmt --check` → exit 0; `cargo clippy --release --all-targets | grep -c '^warning\|^error'` → 0; `git diff -U0 -- '*.rs' | grep '^+' | grep -nE '#[0-9]{3,}|[Rr]eal Portage|let _ = |\.unwrap\(\)'` → only test-code `.unwrap()`; the untracked `tests/mrg.rs` was grepped directly for the same patterns and is clean (it is invisible to the `git diff` gate).

## Verdict

Spec compliance: **PASS**. All five round-1 FIX findings are closed by change or evidence: F1 by five refusal tests covering nine invalid values across the remaining kinds (`tests/mrg.rs:464-586`), F2 by the auth-crate test (`auth.rs:620-643`), F3 by deleting the wrong `Portage:` line, F4 by `MrgValueArgs`, F5 by the two cross-references (`docs:54`, `:473-478`). N1 (`GOOD` `=` form, `tests/mrg.rs:35`), N2 (`is_mrg_hostname` leading-dash refusal + red-proven test) and N5 (note accuracy + clean index) are closed; the one-word `<bin>/mrg` branch is admitted and foreign `mrg` paths are refused at index 0. N3/N4/N6 are correctly left as notes for `#1025`/docs work and nothing from them is in the diff. The change is deny-by-default, every admitted word is table-checked, and the threat-model text is honest about the three risky options.

Strengths, grounded: the pinned set is exact and order-checked (`tests/mrg.rs:68-91` vs `mrg.rs:894-1094`); value kinds mirror the runtime (`validate.rs:822-853` vs `remote/mod.rs:292-374`); the leading-dash host-name defence is real and cited to `ssh.rs:103`; the auth test mirrors the emerge program test; and `--remote-ssh-args` is plainly documented as arbitrary ssh execution (`docs:126-131`).

Task quality: **APPROVED**. Zero BLOCK and zero FIX findings remain; the five NOTEs are optional precision/coverage points that do not change behaviour and need no further round for #1022 to count as done.

LLM/evidence/02.1022-1028/1022/review-2.md
