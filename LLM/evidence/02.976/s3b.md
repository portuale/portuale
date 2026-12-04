# 02.976 S3b — cancel, default options, environment, scope

S3b is the second half of plan slice S3. It adds the four bullets S3a left out
— `cancel` as a terminal `^C`, `--ignore-default-opts`, the job environment,
and the per-job systemd scope — plus the bounded pump exit for a leaked slave.
The protocol crate, the socket and the emulator are unchanged. No pmtest change
and no 976 change outside `crates/portuale-agent/`.

Plan: [`../../02.976-portuale-agent-v0.opus.md`](../../02.976-portuale-agent-v0.opus.md),
S3 (lifetime, default options, environment, `cancel`, tests), review items B1,
B2, B3 and D6 in
[`../../02.976-977-review.md`](../../02.976-977-review.md). S3a baseline:
[`s3a.md`](s3a.md), commit `d61c1428`.

## Provenance (2026-12-04)

- Worktree `/home/vivo/repo/PORTUALE/.worktrees/ponte-976-977-review/portuale`,
  branch `ponte/976-977-review`, HEAD `fff89023` ("Feed the resolver progress
  counters from the request (#977 S2)"). rustc/cargo 1.99.0
  `(b940084d7 2026-09-28)`, the supported 1.96.1 floor is not approached.
- 977 S2 committed its working tree as `fff89023` during this slice. The
  default-member build below compiles that tree; none of 977's files was
  touched here (guard at the end).
- Nothing committed; the changes are for the coordinator.

## What was built

| File | Lines | Change |
|---|---:|---|
| `src/options.rs` | 141 | new: applet recognition and `--ignore-default-opts` insertion |
| `src/runner.rs` | 659 | `cancel`, master sharing, forced `TERM`, `JobScope`, bounded pump |
| `src/job_exec.rs` | 85 | own process group + `tcsetpgrp`, wrapper ignores the interrupt |
| `src/main.rs` | 163 | `--job-scope none|systemd` |
| `src/meta.rs` | 178 | `JobMeta::queued` records `added_options` |
| `src/error.rs` | 70 | `Error::JobNotRunning` |
| `src/lib.rs` | 23 | exports `JobScope`, private `options` |
| `tests/runner.rs` | 524 | 6 new end-to-end tests |
| `Cargo.toml` | +1 | `libc = "0.2"` |
| `Cargo.lock` | +1 | the `libc` edge under `portuale-agent` only |

`git diff --stat` for tracked files: 679 insertions, 59 deletions across 7
files, plus the 141-line new `src/options.rs`.

### `cancel` (B1)

`Runner::cancel(&JobId)` writes one `0x03` (the terminal's `VINTR`) to the
running job's PTY master and records that a cancel was requested. Nothing else
is sent: no `SIGTERM`, no timed `SIGKILL`. A command that ignores `SIGINT`
keeps running. Errors: `UnknownJob` for an id the runner never accepted,
`JobNotRunning` for a known job that is not the running one (including the
window in which the wrapper has just exited), and `Io` if the master cannot be
written. A write that fails with `EIO` — no slave left — is reported as
`JobNotRunning` too.

The master is now an `Arc<File>`: the state holds one clone while the job runs,
the pump thread holds another, and the master is opened non-blocking. The pump
owns no unique descriptor and nothing closes one another thread reads.

`portuale-agent job-exec` gives the command its own process group
(`setpgid(0, 0)`) and makes that group the terminal's foreground group
(`tcsetpgrp`) from the child's `pre_exec`, before `exec`; the wrapper ignores
`SIGINT`, `SIGQUIT` and `SIGTTOU`, and resets those three to `SIG_DFL` in the
child. Without the reset a `/bin/sh` child would inherit the ignored `SIGINT`
and could not trap it. This is the sequence S3a's concern 3 asked for.

A job is recorded `JobState::Cancelled` only when a cancel was requested and the
command ended because of the interrupt: `status.signal == SIGINT` or exit 130.
A command that ignored the interrupt is recorded by its own outcome (exit 0 →
`Done`), with `last_event` mentioning "after a cancel request"; a command
killed by `SIGINT` without a cancel request stays `Failed` with "killed by
signal 2". The wrapper's `status.json` is present whenever the wrapper
survived.

### `--ignore-default-opts` (B3)

`options::add_default_options` recognises an emerge job from two shapes:

- `emerge …`: `Path::file_name(argv[0]) == "emerge"`, insert at index 1;
- `portuale emerge …`: `file_name(argv[0]) == "portuale"` and `argv[1] ==
  "emerge"`, insert at index 2.

The option goes right after the applet token, `user_extra` indices at or after
the insertion point move by one, the added token is returned and stored in
`meta.json`'s `added_options`, and every other argv (sestante applets,
`portuale pretend …`, …) is untouched. A token the client already passed is
not duplicated, and `added_options` then stays empty because the agent added
nothing.

### Job environment (D6)

The wrapper command gets `TERM=xterm-256color` through `Command::env`; nothing
else is set or cleared, so the job inherits the agent's environment (the
service's, once S6 installs it) unchanged. No request field is read:
`env_allow` stays accepted and ignored. The variable is set on the wrapper, so
it is the same value whether the wrapper runs directly or through
`systemd-run`.

### Per-job scope (B2)

`--job-scope none|systemd` (default `none`) selects `JobScope`. With
`systemd`, the wrapper command is

```
systemd-run --quiet --scope --collect --unit=portuale-job-<id>.scope -- <exe> job-exec <dir> -- <argv…>
```

so the job lives in its own transient scope and the service's
`KillMode=control-group` cannot reach it. Without the flag the wrapper is a
direct child, as in S3a. Tests stay on `none`; a real `systemd` job was probed
by hand below. `systemd-run` waits for its scope's command, which is what
`attempt` relies on when it waits for the wrapper.

`--quiet` is an addition to the plan's literal argv: without it `systemd-run`
prints `Running as unit: …` to the wrapper's stderr, which is the job's PTY and
would put a line of tool noise into `pty.raw` and every later view.

### Pump termination (S3a concern 4)

The master is non-blocking (`ioctl(FIONBIO)`), and the pump polls: a
`WouldBlock` sleeps 5 ms, and once the wrapper has exited the pump reads what is
buffered and stops after 100 ms of quiet, with a hard cap of 500 ms even if a
leaked grandchild keeps writing. A normal job still ends on the PTY's `EIO`
immediately. The pump thread exits itself; the master is only dropped after
`join`.

## Tests

`crates/portuale-agent/tests/runner.rs`: 16 end-to-end tests (8 from S3a, 8
new); `src/options.rs` and `src/runner.rs` add 11 unit tests.

| Test | Pins |
|---|---|
| `cancel_types_one_interrupt_into_a_trapping_child` | trap installed before the file appears; `cancel` → trap fires once, `Cancelled`, exit 130, `status.json` exists, a second `cancel` is `JobNotRunning` |
| `cancel_leaves_a_child_that_ignores_interrupts_running` | `trap '' INT`; `cancel` returns, the job is still `Running` 200 ms later; its bounded loop ends `Done`/exit 0 with `last_event` "exit 0 after a cancel request" |
| `cancel_records_a_child_killed_by_the_interrupt_as_cancelled` | `sleep 30` cancelled directly: `Cancelled` with signal 2 and no exit code |
| `a_child_killed_by_sigint_without_a_cancel_request_is_failed` | `SIGINT` with no cancel request: `Failed`, signal 2, reason "killed by signal 2" |
| `cancel_refuses_unknown_and_idle_jobs` | `UnknownJob` for a stranger, `JobNotRunning` for an ended job |
| `emerge_jobs_gain_ignore_default_opts_once` | both applet forms insert after the applet, `added_options` and the `user_extra` shift are recorded, sestante gets nothing, a client-passed flag is not doubled |
| `the_job_environment_is_the_agents_with_a_forced_term` | `TERM=xterm-256color` and the agent's `PATH` unchanged |
| `a_leaked_slave_does_not_block_the_output_pump` | `sh -c 'printf …; sleep 30 &'`: `Done` in under 5 s, `pty.raw` holds the buffered output |
| unit: `the_systemd_scope_wraps_the_wrapper` | the exact `systemd-run` argv, unit name from the job id |
| unit: `no_scope_runs_the_wrapper_directly` | the direct wrapper argv |
| unit: `both_scopes_force_the_terminal_type` | `TERM` is the only environment variable set |
| unit: `options::tests::*` (8) | both applet forms, path-prefixed `emerge`, another applet, duplicate, `user_extra` shift, empty argv |

## Gates (2026-12-04, HEAD fff89023)

Every long command ran through `LLM/tools/scope/scoperun.sh`; `scopewait.sh`
reported `gone: oc-…scope` after each.

| Command | Result |
|---|---|
| `cargo fmt --check` | exit 0, no output |
| `cargo build --release` (default members, 977's tree included) | `Finished \`release\` profile [optimized] target(s) in 0.11s` |
| `cargo clippy --release --all-targets -p portuale-agent -- -D warnings` | `Finished … in 0.07s`, zero warnings |
| `cargo test --release -p portuale-agent` | 11 unit + 16 integration passed, 0 failed; integration in 1.34 s |

## Scope probe (B2)

`systemd-run --user --scope true` works on this host, so the `systemd` path was
probed twice.

**By hand through the user manager** (the brief's condition): the built
wrapper inside `script` (for a PTY) in
`portuale-s3b-probe.scope`; output showed
`0::/user.slice/user-1000.slice/user@1000.service/app.slice/portuale-s3b-probe.scope`,
`TERM=xterm-256color`, and `status.json` `{"exit":0,…}`.

**The real code path, as root** (sudo is passwordless here, so the system
manager accepted the unit):

```
$ sudo target/release/portuale-agent --jobs-dir /tmp/opencode/s3b/root-jobs \
    --job-scope=systemd run -- /bin/sh -c 'cat /proc/self/cgroup; echo scoped-ok; exit 0'
job 1796352088243-4107894-000000
{"job":"1796352088243-4107894-000000","state":"done",…,"exit":0,…}
$ sudo cat /tmp/opencode/s3b/root-jobs/*/pty.raw
0::/system.slice/portuale-job-1796352088243-4107894-000000.scope
scoped-ok
$ sudo cat …/status.json
{"exit": 0, "ended_at_ms": 1796352088281}
```

The job ran in its own `portuale-job-<id>.scope` under `system.slice`, the
wrapper wrote the status, the pump captured the output, and `--quiet` kept the
unit announcement out of `pty.raw`. `meta.wrapper_pid` is the `systemd-run` pid
in this mode, not the wrapper's own pid; S6b must account for that when it
recognises an orphan.

## Musl check (Q8)

`libc` is new to this crate but not to the workspace: `portage-binpkg`,
`portage-util`, `portage-vdb`, `portuale` and `sestante` already depend on
`libc 0.2`, and `Cargo.lock` gains only the `portuale-agent` edge. The S3a musl
probe was repeated with the same staged copy method:

```
$ podman run --rm -v /var/tmp/976-s3b-musl:/stage:Z -w /stage/workspace \
    docker.io/library/alpine:3.24.1 sh -c \
    'apk add --no-cache rust cargo && cargo build --release \
       --target x86_64-alpine-linux-musl -p portuale-agent'
Finished `release` profile [optimized] target(s) in 13.94s
$ file …/release/portuale-agent
ELF 64-bit LSB executable, x86-64, … statically linked, not stripped
$ readelf -d …
There is no dynamic section in this file.
```

The S3a conclusion still holds: no new crate, and the crate still builds
statically on Alpine 3.24.1's musl.

## Guard

Only `crates/portuale-agent/**`, `Cargo.toml` (one dependency line),
`Cargo.lock` (one edge for that dependency) and `LLM/evidence/02.976/` changed.
During the fix round another slice began editing `crates/portuale/src/lib.rs`,
`crates/portuale/src/pretend/mod.rs` and a new `crates/portuale/src/progress.rs`
in the same worktree; those are not S3b's and were not touched here. The
workspace-wide `cargo fmt --check` and `cargo build --release` ran with those
edits present and were green.

## Notes for the next slices

- **S6**: pass `--job-scope=systemd` in the unit. The scope unit name is
  `portuale-job-<id>.scope`; `--collect` removes it when the job ends. The
  service still needs `KillMode`/`FileDescriptorStore` decisions from S6b.
- **S6b**: `wrapper_pid` is `systemd-run`'s pid in scope mode; the wrapper's
  real pid (or the scope unit) must be recovered from the scope before it can
  be used to tell an orphan. The status file is still the authoritative signal
  that the command ended.
- **S5/S4** read `pty.raw`; with a scope in use it no longer starts with
  `systemd-run`'s announcement.
- The wrapper, being a Rust program, has `SIGPIPE` ignored by the Rust runtime,
  and a job inherits that through `exec` (S3a had the same behaviour). Not
  changed here: it is outside S3b, and a command that resets `SIGPIPE` itself
  (shells usually do) is unaffected.

## Fix round 1 (coordinator review, 2026-12-04)

**Finding.** `finish` recorded `JobState::Cancelled` whenever a cancel had been
requested and the job later ended, including a child that ignored `^C` and then
exited 0 — a contradictory `cancelled` with exit 0.

**Old rule.** `cancelled` (the runner's in-memory cancel request) alone selected
`Cancelled`, whatever the command's exit or signal.

**New rule.** `Cancelled` requires both the cancel request and an end caused by
the interrupt: `status.signal == SIGINT` or `status.exit == 130`. Otherwise the
normal rule applies — exit 0 → `Done`, anything else → `Failed` — and
`last_event` gains " after a cancel request" (e.g. `exit 0 after a cancel
request`). A command killed by `SIGINT` without a cancel request stays `Failed`
with "the command was killed by signal 2". `finish` and `Runner::cancel`'s doc
comment state this.

**Tests.**

- `cancel_types_one_interrupt_into_a_trapping_child` (unchanged outcome):
  `Cancelled`, exit 130, and now also pins `last_event == "cancelled (exit
  130)"`.
- `cancel_leaves_a_child_that_ignores_interrupts_running` (changed): still
  `Running` 200 ms after the cancel, then `Done`, exit 0, signal none,
  `last_event == "exit 0 after a cancel request"`.
- `cancel_records_a_child_killed_by_the_interrupt_as_cancelled` (new): a direct
  `/bin/sleep 30` cancelled through the PTY ends `Cancelled`, signal 2, no exit
  code, `last_event == "cancelled"`.
- `a_child_killed_by_sigint_without_a_cancel_request_is_failed` (new): a shell
  `exec`s the sleep, the test signals the pid with `/bin/kill -INT`; the job is
  `Failed`, signal 2, `reason` contains "killed by signal 2".

**Gates repeated at the same HEAD after the fix.**

| Command | Result |
|---|---|
| `cargo fmt --check` | exit 0 |
| `cargo clippy --release --all-targets -p portuale-agent -- -D warnings` | `Finished … in 0.92s`, zero warnings |
| `cargo test --release -p portuale-agent` | 11 unit + 16 integration passed, 0 failed; integration in 1.34 s |
| `cargo build --release` | `Finished … in 39.06s` |
