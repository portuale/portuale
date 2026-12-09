# Fix 1 — Item 6 #1027, phase F round 1 (IMPL-A)

Date: 2026-12-09. Branch: `backlog/1022-1028-ponte` (both repos; no commit,
no push, no `git add` by this worker). Task: review round 1
(`review-1.md`: BLOCK 0, FIX 2, NOTE 4), code answer F1 only (F2 is the
manager's at close-out).

Files this worker edited (only these):
- `crates/portuale/src/remote/stages.rs` (F1: emission out of `pull_file`)
- `crates/portuale/src/remote/tests/events.rs` (new test, existing file)
- `LLM/code-notes/portuale/remote/stages.md` (fixed-behavior paragraph)

`crates/portuale/src/remote/plan.rs` left untouched: `grep` proves every
`pull_file` caller lives in `stages.rs` (definition `:189`, call sites
`:376`, `:515`, `:532`), so there is no fail-hard `pull_file` caller in
`plan.rs` needing an emission.

## Raw outputs, in run order

### 1. `sh LLM/tools/check-work-space.sh` (before any long run)

```
mount         total     free    use threshold
/tmp          62.8G    60.0G    95% ok
/var/tmp      48.0G    48.0G    99% ok

inodes (sanity floor 200000; the run-size guard is --require-inodes):
mount           total       free    use threshold
/tmp          1048576     879539    83% ok
/var/tmp   10737418240 10737418229    99% ok
```

Exit 0.

### 2. RED attempt 1 — new test against the current tree (HANG, test bug)

`cargo test --release -p portuale warn_path_pull_failure`, tail:

```
#0  0x00007f408f6a56f2 __syscall_cancel_arch
...
TID 3179219:
#0  0x00007f408f6a56f2 __syscall_cancel_arch
#1  0x00007f408f71727f read
#2  0x0000561bb7099591 _RNvNtNtNtCs4W4oKcpYuMf_8portuale6remote5tests6eventss_44warn_path_pull_failure_emits_no_remote_error
...
error: test failed, to rerun pass `-p portuale --lib`

Caused by:
  process didn't exit successfully: `.../target/release/deps/portuale-2c8ccba7843b9c6f warn_path_pull_failure` (exit status: 124)
note: test exited abnormally; to see the full output pass --no-capture to the harness.
```

Diagnosis: the test hung, killed by the tree's test watchdog (exit 124).
The test's pipe drain called blocking `read()` in a loop: `EventSink::from_env`
sets `O_NONBLOCK` on its own end only (a pipe's ends are separate open file
descriptions), so the second `read` on the still-open write end slept.
Fixed the test helper (`drain_available` sets `O_NONBLOCK` on the read end,
breaks on `EAGAIN`, retries on `EINTR`), re-ran. No production code changed
between attempt 1 and attempt 2.

### 3. RED attempt 2 — new test against the current tree (FAILS by assertion)

`cargo test --release -p portuale warn_path_pull_failure`, tail:

```
   Compiling portuale v300.83.0 (/home/vivo/repo/PORTUALE/portuale/crates/portuale)
    Finished `release` profile [optimized] target(s) in 48.22s
     Running unittests src/lib.rs (target/release/deps/portuale-2c8ccba7843b9c6f)

running 1 test
test remote::tests::events::warn_path_pull_failure_emits_no_remote_error ... FAILED

failures:

---- remote::tests::events::warn_path_pull_failure_emits_no_remote_error stdout ----

thread 'remote::tests::events::warn_path_pull_failure_emits_no_remote_error' (3243737) panicked at crates/portuale/src/remote/tests/events.rs:1038:5:
a succeeding run carries no remote_error beside its warning: "{\"ev\":\"remote_error\",\"reason\":\"unreachable\",\"detail\":\"mrg: client 127.0.0.1 unreachable:\\nssh: connect to host 127.0.0.1 port 1: Connection refused\\r\\n\"}\n"
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace


failures:
    remote::tests::events::warn_path_pull_failure_emits_no_remote_error

test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 1606 filtered out; finished in 0.01s

error: test failed, to rerun pass `-p portuale --lib`
```

RED by assertion, exactly the reviewed defect: the warn-path pull fires
`remote_error` while the run would succeed. (`error[E` count: 0 — it compiled
first try; the only failure is the assertion.)

### 4. `cargo fmt --check` (after the fix)

First run, one diff (the test helper's `if n < 0 && ...` fit on one line):

```
Diff in /home/vivo/repo/PORTUALE/portuale/crates/portuale/src/remote/tests/events.rs:976:
...
-        if n < 0
-            && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR)
-        {
+        if n < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
             continue;
         }
```

Fixed the line, re-ran: no output, exit 0.

### 5. `python3 LLM/tools/code_notes_index.py` (after adding no new notes file)

No output, exit 0 (only the existing `stages.md` was edited, so the index
is unchanged).

### 6. `cargo clippy --release --all-targets`

```
    Checking portuale v300.83.0 (/home/vivo/repo/PORTUALE/portuale/crates/portuale)
    Checking sestante v300.83.0 (/home/vivo/repo/PORTUALE/portuale/crates/sestante)
    Finished `release` profile [optimized] target(s) in 12.87s
```

`grep -c '^warning\|^error'`: `0`. Zero warnings.

### 7. `cargo build --release`

```
   Compiling portuale v300.83.0 (/home/vivo/repo/PORTUALE/portuale/crates/portuale)
   Compiling sestante v300.83.0 (/home/vivo/repo/PORTUALE/portuale/crates/sestante)
    Finished `release` profile [optimized] target(s) in 47.85s
```

Exit 0.

### 8. `cargo test --release -p portuale remote::tests::events`

```
test remote::tests::events::remote_preflight_events_cover_each_check ... ok
test remote::tests::events::remote_error_clock_skew_for_a_lying_client_clock ... ok
test remote::tests::events::no_event_fd_writes_nothing_and_panics_nothing ... ok
test remote::tests::events::remote_error_unreachable_for_a_refused_port ... ok
test remote::tests::events::remote_error_host_key_changed_for_a_changed_host_key ... ok
test remote::tests::events::remote_error_no_writable_binary_dir_for_a_missing_dir ... ok
test remote::tests::events::remote_error_ledger_mismatch_for_diverged_provenance ... ok
test remote::tests::events::remote_unit_merged_line_shape_and_outcome_vocabulary ... ok
test remote::tests::events::remote_summary_counts_the_resolve_run ... ok
test remote::tests::events::text_output_is_byte_identical_with_and_without_the_event_fd ... ok
test remote::tests::events::warn_path_pull_failure_emits_no_remote_error ... ok

test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 1595 filtered out; finished in 2.01s
```

All 12 green: the 11 existing tests plus the new one. In particular the
fail-hard `pull_file`-adjacent pins still hold: `remote_error_unreachable…`
and `remote_error_host_key_changed…` (both fail at preflight, before any
pull) are unaffected.

### 9. `cargo test --release -p portuale remote::tests::stages`

```
test result: ok. 20 passed; 0 failed; 0 ignored; 0 measured; 1587 filtered out; finished in 0.23s
```

All 20 green, including the warn-path pins
`install_keeps_build_time_env_when_pull_fails` (step tag `pull`, build-time
env byte-identical) and `ship_old_hook_envs_warns_when_both_pulls_fail`
(warning carries the pf and the bz2 error).

### 10. `cargo test --release -p portuale remote::` (local suite)

```
test result: ok. 108 passed; 0 failed; 0 ignored; 0 measured; 1499 filtered out; finished in 2.01s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

108 passed, 0 failed. (Full workspace suite not run: the manager runs
Gate G.)

### 11. Diff scope of this fix round

`git diff HEAD --stat` for the three touched files; the other modified files
(`backlog-tasks.md`, `event.rs`, `events.rs`, `ledger.rs`, `plan.rs`,
`tests/mod.rs`, code notes) predate this round (item 6, phase C) and were not
edited here. `crates/portuale/src/remote/tests/events.rs` is a new untracked
file from phase C+T, extended here by one test plus one helper.

`git diff HEAD -- crates/portuale/src/remote/stages.rs` (the whole F1 hunk):

```diff
@@ -200,6 +200,11 @@ pub(crate) fn pull_file(
             let code = output.status.code();
             let stderr = String::from_utf8_lossy(&output.stderr);
             if !output.status.success() && is_transport_error(code, &stderr) {
+                // No event here: every caller folds the pull failure into
+                // a warning and the merge continues, so there is no
+                // failure to report beside. The message keeps the ssh
+                // sentences and the `unreachable:` marker, so a fail-hard
+                // site still classifies it.
                 return Err(format!(
                     "mrg: client {} unreachable:\n{stderr}",
                     ctx.hostname
```

(HEAD's `pull_file` never emitted; phase C added the typed emission on top
of this message shape; this round removes exactly that addition.)

`grep remote_error|RemoteErrorReason` in `stages.rs`: no matches (the removed
block held the only uses; they were fully-qualified paths, so no import to
clean). `grep pull_file\(` in `remote/`: definition `:189` plus call sites
`:376`, `:515`, `:532` — all inside `stages.rs`, all warn-path.

## REPORT

### F1 fixed how (emission sites before/after)

- Before: `pull_file` (`stages.rs`, ssh-transport branch) classified the
  transport failure from `code` + `stderr` (`host_key_changed` when the two
  ssh sentences were present, else `unreachable`) and emitted `remote_error`
  inline — but all three callers swallow the `Err` into warnings
  (`install_regenerated_env` `:376` returns the warn-tagged `("pull", …)`
  `Err` to `finish_postinst_regen`, which warns and continues;
  `ship_old_hook_envs` `:515`/`:532` folds both pull errors into
  `warnings` and continues). A succeeding run could therefore carry a
  `remote_error`, contradicting the manager's Q2 decision (swallowed
  warnings emit nothing) and the `event.rs` schema doc ("one remote failure
  beside its report").
- After: the emission is gone from `pull_file`. No emission was added
  anywhere: a `grep` over `remote/` proves there is no fail-hard `pull_file`
  caller — every caller is warn-path — so there is no site that should emit
  for a pull. The typed classification is kept through the message, not
  through message matching: the returned `Err` keeps the verbatim ssh
  stderr (both host-key sentences when present) under the `mrg: client
  <host> unreachable:` marker, so `classify_remote_error` at any fail-hard
  site (preflight, ledger, plan) still resolves `host_key_changed` /
  `unreachable` if such a message ever surfaces there. The fail-hard
  emission pattern itself is unchanged elsewhere (`ledger.rs:125-145`,
  `preflight.rs:351-356`, `plan.rs` unit/preflight/ledger sites).
- `plan.rs` untouched: no `pull_file` caller lives there (verified by
  `grep`; all call sites are in `stages.rs`).
- No printed line, exit code, or warn/continue behaviour changed — only
  where the event fires. The `Err` text, the `("pull", …)` step tag, and
  the warning shapes are byte-identical (pinned by the stages warn tests
  and the new test's `contains("unreachable:")` assertion).

### The no-error-on-warn proof

New test `warn_path_pull_failure_emits_no_remote_error` in the existing
`crates/portuale/src/remote/tests/events.rs` (same-item file, no new test
file). It installs the process-wide sink in-process (under
`EVENT_TEST_LOCK`), drives `install_regenerated_env` over the ssh transport
at a refused port (`127.0.0.1:1`, a transport error with no DNS involved),
and asserts: the call fails with step tag `pull` (the warn path is really
exercised), the message still classifies as `Unreachable`, and the drained
pipe holds zero `remote_error` lines. Order with outputs: RED first (§3
above — the event fired with reason `unreachable` on the current tree),
then the one-block production fix, then GREEN (§8 — 12/12 with the 11
pre-existing tests untouched and still passing).

The existing local-transport warn tests could not observe this defect (the
`Local` branch never emitted), so no existing test fit the red-first slot;
the new test uses the ssh branch, the only one that ever emitted. The test
leaks its pipe write end deliberately (documented in-test): the installed
global sink keeps the fd number, and a reused number could feed a later
test's pipe. Verified harmless: no test asserts a global no-sink state
(`no_sink_formats_nothing` uses explicit `None` sinks), stray post-test
writes land in a readerless pipe and are dropped by `write_line`, never
failing a run — and the `remote::` suite passes with it installed.

### Commands and results

| Command | Result |
|---|---|
| `sh LLM/tools/check-work-space.sh` | exit 0, `/tmp` 95% free, `/var/tmp` 99% free |
| new test vs current tree (attempt 1) | HANG (test-drain bug), watchdog exit 124; fixed helper, no prod change |
| new test vs current tree (attempt 2) | FAILED by assertion (the `remote_error` line quoted in §3), 0 compile errors |
| `cargo fmt --check` | 1 diff in the new helper, fixed → exit 0 |
| `python3 LLM/tools/code_notes_index.py` | no output, exit 0 |
| `cargo clippy --release --all-targets` | 0 warnings/errors |
| `cargo build --release` | exit 0 |
| `cargo test --release -p portuale remote::tests::events` | 12 passed, 0 failed |
| `cargo test --release -p portuale remote::tests::stages` | 20 passed, 0 failed |
| `cargo test --release -p portuale remote::` | 108 passed, 0 failed |
| full workspace suite | NOT run (manager's Gate G) |

### OWNER QUESTION

None blocking. Two notes for the manager, neither needing Portage source:

1. F2 (`#1027` backlog entry still says "S0 decides…") is untouched here
   per the brief — it is the manager's close-out edit.
2. The `#1027` entry's oracle line ("existing `progress` event shape plus
   `docs/remote-merge.md`; Portage has no remote mode") stands: the new
   test follows the file's existing docstring convention (review N1), since
   no Portage `file:line` can exist for remote mode.
