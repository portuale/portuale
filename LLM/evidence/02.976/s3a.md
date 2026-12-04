# 02.976 S3a — job runner core: one process per job in a PTY

S3a only: the new workspace member `crates/portuale-agent` (library + binary),
its job directory and `meta.json`/`status.json`, the PTY spawn, the wrapper
(`portuale-agent job-exec`) and the FIFO queue of one. No socket, no cancel, no
scope and no emulator: those are S3b, S4, S5, S6 and S6b. No pmtest change, and
no 976 change in `crates/portuale` or `crates/sestante` (guard below).

Plan: [`../../02.976-portuale-agent-v0.opus.md`](../../02.976-portuale-agent-v0.opus.md),
S3 (first paragraph, lifetime bullets, job environment); PTY facts from
[`s0.md`](s0.md) §1. Message layer: `crates/portuale-agent-proto` (S1).

## Provenance (2026-12-04)

- Worktree `/home/vivo/repo/PORTUALE/.worktrees/ponte-976-977-review/portuale`,
  branch `ponte/976-977-review`, HEAD `18e83b6c` ("Add the agent protocol crate
  and its framing (#976 S1)"). rustc/cargo 1.99.0 `(b940084d7 2026-09-28)`.
- 977 S2 is editing `crates/portage-repo`, `crates/portage-util` and
  `crates/portuale/src/pretend/` in the same worktree. None of those files was
  touched here; the default-member build compiles 977's in-progress tree and is
  green.
- Nothing committed; `crates/portuale-agent/` is untracked for the coordinator.

## What was built

`crates/portuale-agent`, a `members` entry that is **not** a `default-members`
entry (the default list is byte-for-byte the old one; `cargo metadata` checked).
Dependencies: `portuale-agent-proto`, `serde` (derive), `serde_json`, and
`rustix` with `process`, `pty` and `termios`.

| File | Lines | Content |
|---|---:|---|
| `src/lib.rs` | 22 | crate docs and the public surface |
| `src/error.rs` | 64 | `Error`/`Result` |
| `src/ids.rs` | 28 | `<unix_ms>-<pid>-<seq>` ids and `now_ms` |
| `src/meta.rs` | 173 | `JobMeta`, `JobStatus`, atomic save/load, file names |
| `src/pty.rs` | 87 | `openpts` pair, window size, `setsid` + `TIOCSCTTY` spawn |
| `src/job_exec.rs` | 43 | the wrapper that runs the command and records its status |
| `src/runner.rs` | 356 | `Runner`, the FIFO queue, the drain thread, the output pump |
| `src/main.rs` | 138 | `run` and the hidden `job-exec` |
| `tests/runner.rs` | 288 | 8 end-to-end tests with real PTYs and real children |

### Job directory

`<jobs>/<id>/` holds `meta.json`, `pty.raw` (created empty at submit, written
from the start of the job) and, once the command ends, `status.json`. The id is
`<unix_ms>-<pid>-<seq>` with the pid zero-padded to 7 and the sequence to 6
digits, so a string sort is an age sort. The sequence is one process-wide
`AtomicU64`, so two runners in one test binary cannot collide.

### `meta.json` (format version 1)

`format_version`, `job`, `state` (the proto's `JobState`), `argv` as executed,
`user_extra`, `added_options` (empty here), `cols`, `rows`, `created_at_ms`,
`started_at_ms`, `ended_at_ms`, `wrapper_pid`, `exit`, `signal`, `reason`,
`last_event`. Optional fields are omitted when unset. Every write goes through
a `.tmp` file plus `rename`, so a concurrent reader sees a whole record.
`status.json` is `{exit, signal, error, ended_at_ms}`, written by the wrapper
once the command is gone.

### PTY and wrapper

- `pty::open` opens `/dev/ptmx` (`RDWR|NOCTTY|CLOEXEC`), unlocks it, opens the
  slave by `ptsname` (`RDWR|NOCTTY|CLOEXEC`) and sets the window size.
- `pty::spawn_in_new_session` puts the slave on all three standard streams and,
  in `pre_exec`, calls `setsid` then `ioctl(TIOCSCTTY)`. This is the same
  pattern portuale uses for phase scripts (#408). The terminal keeps the
  kernel's default settings, so ONLCR is on.
- The PTY child is `portuale-agent job-exec <jobdir> -- <argv…>`. The wrapper
  runs the command directly (`Command::status`, no shell), waits, writes
  `status.json`, and always exits 0. The agent reaps the wrapper only to avoid
  a zombie; the job's status comes from the file. The test that runs `exit 3`
  proves the distinction: an agent reading the wrapper's own status would
  record 0.
- One thread reads the master and appends every chunk to `pty.raw`; the Linux
  `EIO` that a PTY read reports when the last slave closes is treated as end of
  stream. The agent drops its own slave and the `Command`'s copies immediately
  after `spawn`, which is what makes that EOF arrive at all.
- Environment is inherited unchanged; nothing from a request is read or
  forwarded. `env_allow` is accepted by the type and ignored.

### Queue

`Runner::new(jobs_dir)` / `Runner::with_executable(jobs_dir, exe)` start one
worker thread. `submit` writes the `queued` record and enqueues the id;
the worker takes the oldest id, runs it to its end, stores the final
`JobInfo`, and only then takes the next one (FIFO of one, D7).
`wait(job)` blocks on a condvar until that job is terminal and returns its
record; `info(job)` re-reads `meta.json` from disk, which is what the tests poll
to observe the ordered states.

## Decisions and deviations from the brief

1. **`--jobs-dir` names the job root, default `/var/lib/portuale-agent/jobs`.**
   The brief's parenthetical says default `/var/lib`; the plan's Q6 says the
   jobs live in `/var/lib/portuale-agent/jobs/<id>/`. One meaning for the flag
   and for `Runner::new(jobs_dir)` is worth more than the literal default, and
   `/var/lib` alone would put the jobs beside `portage/`. The CLI and the
   library therefore take the same directory: the one that directly holds the
   `<id>` subdirectories.
2. **`serde` with derive is a direct dependency**, beyond the three the brief
   lists. `JobMeta`/`JobStatus` are read back by the wrapper, the runner and
   (later) S6b, so a derived `Deserialize` is cheaper and less error-prone than
   hand-parsing `serde_json::Value`. `serde` is already in `Cargo.lock` via the
   proto crate; `Cargo.lock` gains only the `portuale-agent` package entry.
3. **The id is zero-padded** (`013`-`07`-`06`) to make the string order the age
   order, which the brief asks for ("sortable") and plain decimal pid widths
   would not guarantee.
4. **`meta.json` carries three fields the brief does not list**: `signal`
   (a command killed by a signal has no exit code), `reason` (the recorded
   explanation the missing-command test asserts) and `wrapper_pid` (S6b needs
   it to recognise an orphan).
5. **No transient scope** (S3b), no `TERM` forcing (S3b), no `cancel` (S3b),
   no `--ignore-default-opts` (S3b). The wrapper is used even without systemd,
   as the plan requires.

## Tests

`crates/portuale-agent/tests/runner.rs`, 8 tests, unprivileged, real PTYs and
`/bin/sh -c` children; the wrapper is the test package's own built binary
(`env!("CARGO_BIN_EXE_portuale-agent")`).

| Test | Pins |
|---|---|
| `the_exit_code_is_read_from_the_wrapper_file` | `exit 3` recorded as `failed`/`exit: 3`; the wrapper itself exits 0 |
| `a_second_job_waits_for_the_first` | the second job is `queued` while the first runs, then reaches `running` only after the first's `ended_at_ms`, then `done` |
| `pty_raw_holds_the_output_after_the_line_translation` | `pty.raw` is exactly `one\r\ntwo\r\n` (ONLCR; the runner leaves the kernel's default termios in place) |
| `the_child_has_the_pty_as_its_controlling_terminal` | the command's parent and session id both equal `meta.wrapper_pid`; `/dev/tty` opens; `tty_nr` is not 0; the session differs from the agent's |
| `meta_records_argv_user_extra_state_times_and_size` | `format_version`, argv, `user_extra: [2]`, empty `added_options`, state, `created ≤ started ≤ ended`, `91×37` recorded and seen by `stty size` |
| `a_missing_command_fails_and_the_queue_moves_on` | a nonexistent program is `failed` with a `reason` containing `failed to start`; the next job runs afterwards |
| `job_ids_sort_by_age` | three ids sort by age and are unique |
| `an_empty_argv_is_refused` | `Error::EmptyArgv`; `wait` on an unknown id is `UnknownJob` |

The flag-file scripts in the FIFO test are bounded (500 × 10 ms), so a failed
assertion cannot hang the runner's shutdown.

CLI smoke test (this also exercises `Runner::new`'s `current_exe` path, which
the integration tests bypass through `with_executable`):

```
$ target/release/portuale-agent --jobs-dir /tmp/opencode/s3a-cli run \
    --rows 24 --cols 80 -- /bin/sh -c 'stty size; printf "hi\n"; exit 0'
job 1796350930472-3311241-000000
{"job":"…","state":"done",…,"exit":0,…}
$ od -c /tmp/opencode/s3a-cli/*/pty.raw
0000000   2   4       8   0  \r  \n   h   i  \r  \n
```

## Gates (2026-12-04)

All long commands ran through `LLM/tools/scope/scoperun.sh`; `ocgrep.sh`
reported `RUNNING` only while a gate actually ran and `ocstop.sh` was used once
on the first, broken test run (below).

| Command | Result |
|---|---|
| `cargo fmt --check` | exit 0, no output |
| `cargo build --release` (default members, 977's tree included) | `Finished \`release\` profile … in 0.21s` |
| `cargo build --release -p portuale-agent` | `Finished … in 7.94s` |
| `cargo clippy --release --all-targets -p portuale-agent` | zero warnings (also with `-- -D warnings`) |
| `cargo clippy --release --all-targets -p portuale-agent -p portuale-agent-proto` | exit 0 with `-- -D warnings` |
| `cargo test --release -p portuale-agent` | 8 passed, 0 failed (0.13 s) |
| `cargo test --release -p portuale-agent-proto` | 19 passed, 0 failed (unchanged) |
| `cargo metadata` check | 19 default members, unchanged; `portuale-agent` is a member, not a default member |

First test run: all seven non-trivial tests hung. Cause: the parent's
`Command` still owned three clones of the slave after `spawn`, so the master
never saw the last slave close. `drop(wrapper)` after `spawn` fixed it; the
stale scope was stopped with `ocstop.sh`.

## Musl check (Q8)

Staged copy of the workspace (never the live `target/`):

```sh
root=/var/tmp/976-s3a-musl
mkdir -p "$root/workspace"
cp -a Cargo.toml Cargo.lock .cargo "$root/workspace/"
cp -a crates "$root/workspace/"
podman run --rm -v "$root":/stage:Z -w /stage/workspace \
  docker.io/library/alpine:3.24.1 sh -c \
  'apk add --no-cache rust cargo && cargo build --release \
     --target x86_64-alpine-linux-musl -p portuale-agent'
```

Result: `Finished \`release\` profile [optimized] target(s) in 14.96s`, exit 0
(the image is `alpine:3.24.1`, id `d529dd0c6e55`; crates.io was reachable).

```
$ file target/x86_64-alpine-linux-musl/release/portuale-agent
ELF 64-bit LSB executable, x86-64, … statically linked, not stripped
$ readelf -d target/x86_64-alpine-linux-musl/release/portuale-agent
There is no dynamic section in this file.
```

`rustix` (linux_raw backend), `serde`/`serde_json` and the PTY code build on
Alpine's musl target with no change to `musl/Containerfile` (which still builds
its own package set; `portuale-agent` is not added there in S3a).

## Guard

`git diff --stat main -- crates/portuale crates/sestante` is **not empty** on
this branch because 977 shares it (the event sink and S2's resolver work). No
976 slice touched either crate: this slice's tracked changes are
`Cargo.toml` (+1 line), `Cargo.lock` (+10 lines, the new package entry) and the
new untracked `crates/portuale-agent/` (1,214 lines).

## Notes for the next slices

- **S3b (`cancel`/`^C`) must split the process group.** The wrapper is the
  session leader and spawns the command without a new group, so both are in the
  terminal's foreground group. A `^C` written to the master would also kill the
  wrapper before it records `status.json`; S3b should put the command in its own
  group (`setpgid`) and hand it the terminal (`tcsetpgrp`) so the wrapper
  survives to record `signal: 2` / `cancelled`. This slice deliberately leaves
  the wrapper minimal, as its brief describes.
- **S3b/S6b**: `meta.wrapper_pid` and `status.json` are already there; the
  "wrapper gone, status present" case is how S6b closes a job after a restart.
- **S4** reads `pty.raw`; **S5** serves it through `log`.
- The agent never reads stdin from the job and never writes to the master, so a
  command that reads the terminal blocks until it exits or is cancelled
  (`cancel` is S3b).
- `pty.raw` is created at submit and truncated when the job starts; a reader
  between the two sees an empty file, never a stale stream.
