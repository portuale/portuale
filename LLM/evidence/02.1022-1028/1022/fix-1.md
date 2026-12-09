# Fix round 1 for #1022 (IMPL-A, phase F round 1)

Branch: `backlog/1022-1028-ponte`. Date: 2026-12-08.
Answers review-1.md (BLOCK 0, FIX 5, NOTE 7). No commit, no push.

## 1. Red run: new F1 + N2 tests against the unchanged tree

Command: `cargo test --release -p portuale-agent-proto mrg` (after appending
the six new tests, before any production change):

```
test tests::mrg::mrg_options_are_the_pinned_set ... ok
test tests::mrg::mrg_refuses_a_non_numeric_uint ... ok
test tests::mrg::mrg_refuses_a_placement_outside_server_or_client ... ok
test tests::mrg::mrg_refuses_a_path_positional ... ok
test tests::mrg::mrg_refuses_a_port_outside_1_to_65535 ... ok
test tests::mrg::mrg_refuses_a_relative_key_file ... ok
test tests::mrg::mrg_refuses_a_relative_path_for_an_abs_path_option ... ok
test tests::mrg::mrg_refuses_a_run_without_getbinpkgonly ... ok
test tests::mrg::mrg_refuses_a_user_typed_word_that_changes_the_command ... ok
test tests::mrg::mrg_refuses_a_vdb_placement_outside_server_or_client ... ok
test tests::mrg::mrg_refuses_an_option_without_its_value ... ok
test tests::mrg::mrg_refuses_an_unknown_option ... ok
test tests::mrg::mrg_refuses_remote_options_without_a_hostname ... ok
test tests::mrg::mrg_accepts_a_complete_remote_run ... ok

failures:

---- tests::mrg::mrg_refuses_a_hostname_with_a_leading_dash stdout ----

thread 'tests::mrg::mrg_refuses_a_hostname_with_a_leading_dash' (1880795) panicked at crates/portuale-agent-proto/src/tests/mrg.rs:19:10:
["--getbinpkgonly", "--remote-hostname", "-oProxyCommand=curl"] should have been refused: Validated { class: Mrg, positionals: [], options: [ValidatedOption { long: "--getbinpkgonly", index: 0 }, ValidatedOption { long: "--remote-hostname", index: 1 }] }
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace


failures:
    tests::mrg::mrg_refuses_a_hostname_with_a_leading_dash

test result: FAILED. 16 passed; 1 failed; 0 ignored; 0 measured; 42 filtered out; finished in 0.00s

error: test failed, to rerun pass `-p portuale-agent-proto --lib`
```

Result: the five F1 tests PASS immediately (the code already refuses those
shapes; recorded as already-covered, not forced to fail). The N2 test FAILS
by assertion, proving the gap: `-oProxyCommand=curl` was accepted as a host
name.

## 2. Green run: full `mrg` test module after all changes

Command: `cargo test --release -p portuale-agent-proto mrg`:

```
test tests::mrg::mrg_refuses_a_hostname_with_shell_syntax ... ok
test tests::mrg::mrg_refuses_a_non_numeric_uint ... ok
test tests::mrg::mrg_refuses_a_path_positional ... ok
test tests::mrg::mrg_refuses_a_hostname_with_a_leading_dash ... ok
test tests::mrg::mrg_refuses_a_port_outside_1_to_65535 ... ok
test tests::mrg::mrg_refuses_a_placement_outside_server_or_client ... ok
test tests::mrg::mrg_refuses_a_relative_key_file ... ok
test tests::mrg::mrg_refuses_a_relative_path_for_an_abs_path_option ... ok
test tests::mrg::mrg_refuses_a_run_without_getbinpkgonly ... ok
test tests::mrg::mrg_refuses_a_user_typed_word_that_changes_the_command ... ok
test tests::mrg::mrg_refuses_a_vdb_placement_outside_server_or_client ... ok
test tests::mrg::mrg_refuses_an_unknown_option ... ok
test tests::mrg::mrg_refuses_an_option_without_its_value ... ok
test tests::mrg::mrg_refuses_remote_options_without_a_hostname ... ok
test tests::mrg::mrg_accepts_a_complete_remote_run ... ok

test result: ok. 17 passed; 0 failed; 0 ignored; 0 measured; 42 filtered out; finished in 0.00s
```

## 3. Auth tests (F2 location)

Command: `cargo test --release -p portuale-agent --lib auth`:

```
running 20 tests
test auth::tests::a_non_root_peer_with_another_gid_is_refused ... ok
test auth::tests::a_non_root_peer_with_the_ponte_gid_is_admitted ... ok
test auth::tests::absolute_eprefix_joins ... ok
test auth::tests::allowlist_validator_accepts_an_allowed_job ... ok
test auth::tests::accepts_programs_only_from_the_trusted_bin_directory ... ok
test auth::tests::allowlist_validator_admits_the_config_update_applets ... ok
test auth::tests::config_update_needs_the_root_shell_flag ... ok
test auth::tests::empty_eprefix_is_root ... ok
test auth::tests::index_counts_from_args_not_argv ... ok
test auth::tests::program_paths_are_normalised_lexically ... ok
test auth::tests::refuses_a_program_that_is_not_the_agent_s ... ok
test auth::tests::refuses_an_mrg_program_outside_the_trusted_bin_directory ... ok
test auth::tests::root_is_admitted_whatever_its_effective_group ... ok
test auth::tests::relative_eprefix_refuses_to_start ... ok
test auth::tests::root_shell_argv_is_fixed ... ok
test auth::tests::root_shell_without_the_flag_is_not_allowed ... ok
test auth::tests::user_extra_is_shifted_with_the_program_words ... ok
test auth::tests::file_narrows_the_table ... ok
test auth::tests::option_narrowing_refuses_an_unlisted_option ... ok
test auth::tests::option_narrowing_keeps_a_listed_option ... ok

test result: ok. 20 passed; 0 failed; 0 ignored; 0 measured; 42 filtered out; finished in 0.00s
```

The new `refuses_an_mrg_program_outside_the_trusted_bin_directory` passes
(the `#[cfg(test)]` module exists in `auth.rs`, so the test went there, not
into the proto crate). It passed immediately: the `<bin>/mrg` branch already
admitted and the foreign paths were already refused; recorded as
already-covered.

## 4. Runner mrg test

Command: `cargo test --release -p portuale-agent --test runner mrg`:

```
running 1 test
test mrg_local_transport_job_runs_to_exit_zero ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 33 filtered out; finished in 0.29s
```

## 5. Format, lints, build

Command: `cargo fmt --check && echo FMT_OK`:

```
FMT_OK
```

(One fmt nit in the new leading-dash test was fixed first: the two-word
`let words = [...]` collapsed to one line.)

Command: `cargo clippy --release --all-targets 2>&1 | grep -c '^warning\|^error'`:

```
0
```

Command: `cargo build --release 2>&1 | tail -n 3`:

```
   Compiling portuale-agent-proto v300.83.0 (/home/vivo/repo/PORTUALE/portuale/crates/portuale-agent-proto)
   Compiling portuale-agent v300.83.0 (/home/vivo/repo/PORTUALE/portuale/crates/portuale-agent)
    Finished `release` profile [optimized] target(s) in 8.02s
```

## 6. Code-notes index

Command: `python3 LLM/tools/code_notes_index.py && git diff --stat -- LLM/code-notes/INDEX.md`:

```
 LLM/code-notes/INDEX.md | 2 +-
 1 file changed, 1 insertion(+), 1 deletion(-)
```

INDEX line 616 now reads: `.../validate.md) — The closed allowlist applied to an agent job's \`emerge\` and \`mrg\` argv.`

## 7. Final re-run after the fmt fix

```
mrg module:  test result: ok. 17 passed; 0 failed (42 filtered out)
auth lib:    test result: ok. 20 passed; 0 failed (42 filtered out)
runner mrg:  test result: ok. 1 passed; 0 failed (33 filtered out)
```

The full workspace suite was not run, per the task brief.

# REPORT

## F1 (refusal tests for every remaining kind) — fixed by tests
Six new tests in `crates/portuale-agent-proto/src/tests/mrg.rs`, each
asserting index/token/reason like the existing ones:
- `mrg_refuses_a_choice_outside_the_closed_set` (`--remote-transport bogus`,
  `--remote-strict-host-key-checking bogus`; refused at the value word,
  index 4, `not allowed for this job`).
- `mrg_refuses_a_non_numeric_uint` (`--remote-timeout x`,
  `--remote-max-clock-skew x`; same shape).
- `mrg_refuses_a_relative_path_for_an_abs_path_option`
  (`--remote-portuale-binary`, `--remote-portuale-dir`, `--remote-workdir`
  with `relative/path`; same shape).
- `mrg_refuses_a_vdb_placement_outside_server_or_client`
  (`--remote-vdb=elsewhere:/x` at index 3, whole word as token).
- `mrg_refuses_an_option_without_its_value` (`--remote-port` with no value;
  index 3, `missing value` — the `REASON_MISSING_VALUE` branch at old
  `validate.rs:762`).
All five F1 tests passed on the first run against the unchanged tree, so they
pin already-covered refusals; recorded honestly per the brief rather than
forced to fail.

## F2 (one-word `mrg` program path) — fixed by test
`auth.rs` has a `#[cfg(test)] mod tests`, so the test went there:
`refuses_an_mrg_program_outside_the_trusted_bin_directory` accepts
`/usr/bin/mrg --getbinpkgonly --remote-hostname localtest` and refuses `mrg`,
`./mrg`, `/tmp/evil/mrg` with `program not allowed` at index 0, mirroring
`refuses_a_program_that_is_not_the_agent_s`. It passed immediately (both
`split_program` branches at `auth.rs:320-321` already behave this way);
recorded as already-covered. No agent-crate test was placed in the proto
crate, so no OWNER QUESTION.

## F3 (wrong `Portage:` citation) — fixed by code
Deleted the `// Portage: mrg.rs, OPTIONS (no remote mode exists in Portage
itself).` line under `MrgOption` in `validate.rs`. The `///` doc above it
(the oracle statement) is kept; the `mrg.rs::OPTIONS` file:line reference
lives in `LLM/code-notes/portuale-agent-proto/validate.md`.

## F4 (`check_mrg_value` arity) — fixed by code
`check_mrg_value` now takes one `MrgValueArgs { option, value, value_at,
args }` struct (mirroring the existing `OptionCheck` shape); the single call
site in `validate_mrg` builds the struct. No behaviour change; the mrg module
is green.

## F5 (attacker-table / out-of-scope cross-reference) — fixed by docs
- The compromised-ponte row's "What is left" now names, through the `mrg`
  class, arbitrary ssh command execution, use of any key file the agent user
  can read, and shipment of any file the agent user can read, with a pointer
  to "Threat model of the `mrg` class".
- The "No sandbox around a job" out-of-scope bullet now states the same for
  an accepted `mrg` job (`--remote-ssh-args`, `--remote-key-file`,
  `--remote-portuale-binary`) with the same pointer.

## N1 (`=` form in GOOD) — fixed by test
`GOOD` now carries `--remote-ssh-args=-o StrictHostKeyChecking=no` as one
word, so the "complete good argv" is a runnable job (`mrg.rs:2215-2218`: a
value starting with `-` needs the `=` form). The validator accepts both
spellings, so `mrg_options_are_the_pinned_set` (separate-word values) still
passes unchanged.

## N2 (hostname starting with `-`) — fixed by code + red-proven test
`is_mrg_hostname` now also requires `!value.starts_with('-')`, with a `//`
comment giving the non-obvious why (the runtime passes the host name to ssh
bare, so `-oProxyCommand=...` would become an ssh option). Test
`mrg_refuses_a_hostname_with_a_leading_dash` covers both the separate-word
and the `=` spelling; it FAILED by assertion before the fix (section 1 above:
`-oProxyCommand=curl` was accepted) and passes after. Host names never start
with `-`, so no legit value breaks.

## N5 (code-note accuracy) — fixed by note + index script
- The `## JobClass::Mrg` bullet now cites `mod.rs:366-370` for
  `--remote-portuale-dir` only, and names the entry's stricter rule for
  `--remote-key-file`, `--remote-portuale-binary` and `--remote-workdir`
  (the runtime leaves those loose); the hostname parenthetical now also notes
  the leading-`-` refusal.
- The note file's summary line now covers the `mrg` argv, and
  `python3 LLM/tools/code_notes_index.py` was re-run (INDEX line 616 updated).

## Explicitly not touched (manager decisions)
N3 (gate token shape), N4 (getbinpkgonly-less preflight; #1025 S0 input), N6
(remote-merge phantoms): no change, as instructed.

## OWNER QUESTION
None. Every item was settled from Portage source, the runbook, or the review
itself; no other file needed to change.

## Files changed (this round only)
- `crates/portuale-agent-proto/src/tests/mrg.rs` (F1 tests, N1 fixture, N2
  test)
- `crates/portuale-agent-proto/src/validate.rs` (F3 citation, F4
  `MrgValueArgs`, N2 leading dash)
- `crates/portuale-agent/src/auth.rs` (F2 test only)
- `docs/portuale-agent-network.md` (F5 cross-references)
- `LLM/code-notes/portuale-agent-proto/validate.md` (N5 accuracy + summary)
- `LLM/code-notes/INDEX.md` (regenerated by the index script)
