# 02.976 S6b — the job survives an agent restart

S6b keeps a running job's PTY master in systemd's file descriptor store, hands
it back to the next agent through socket activation, replays `pty.raw` into a
fresh emulator without re-freezing rows, drains the master again, and closes the
record from the wrapper's `status.json`. A running record whose terminal is gone
becomes `orphaned`; a record from a newer agent is refused instead of guessed.

Plan: [`../../02.976-portuale-agent-v0.opus.md`](../../02.976-portuale-agent-v0.opus.md),
S6b, review item B2 and owner question 6. Brief:
`.superpowers/sdd/02.976/s6b-brief.md`. S6 baseline: [`s6.md`](s6.md).

## Provenance (2026-12-04)

- Worktree `/home/vivo/repo/PORTUALE/.worktrees/ponte-976-977-review/portuale`,
  branch `ponte/976-977-review`, HEAD `a865f44b` (another slice's commit
  "Record the pmtest contract tests for the progress event (#977 S3)" landed
  while this slice ran; the S6b changes are uncommitted beside it).
- Host rustc/cargo 1.99.0, host systemd 262.1, kernel 6.18.65.
- Alpine 3.24.1 container rustc 1.96.1 (the workspace floor).
- Systemd container: Debian 13 (trixie), systemd 257.13. Alpine 3.20-3.24 have
  **no** systemd package (`apk search -x systemd` finds only `systemd-boot` and
  `systemd-efistub`), so no Alpine systemd image can be built. The agent under
  test is the statically linked Alpine/musl binary (the binary Alpine ships),
  run in a Debian systemd container. This is the one deviation from "an Alpine
  systemd container"; it is a tooling fact, not a short cut in the test.
- Nothing committed. `crates/portuale`, `crates/portage-repo`,
  `crates/portage-util` untouched; no pmtest change; no merge-path change.

## What was built

| File | Change |
|---|---|
| `crates/portuale-agent/src/notify.rs` | new: `FDSTORE`/`FDSTOREREMOVE` datagrams over `$NOTIFY_SOCKET`, `SCM_RIGHTS` send via libc, fd-name parse/build |
| `crates/portuale-agent/src/server.rs` | socket activation now returns `Started { listener, stored }`; listener identified by `SO_ACCEPTCONN`, job masters by `LISTEN_FDNAMES=job-<id>`; all activation variables removed before threads |
| `crates/portuale-agent/src/runner.rs` | startup scan (orphans, status-closed jobs, newer format, queued jobs), `Runner::adopt`, replay + reattach pump with a `status.json` end marker, stored-fd removal when a job ends, orphan watcher |
| `crates/portuale-agent/src/main.rs` | serve passes the inherited stored jobs to `Runner::adopt` |
| `crates/portuale-agent/src/lib.rs` | `notify` module, `StoredJob` export, crate docs |
| `crates/portuale-agent/tests/emulator.rs` | the real S0 capture replays with the same frozen count and screen |
| `crates/portuale-agent/tests/notify.rs` | new: a real Unix datagram delivers the message and the descriptor (`SCM_RIGHTS`), removal carries none |
| `crates/portuale-agent/tests/recovery.rs` | new: orphaned record closes from a later status; running + status closes on startup; newer format orphaned and unknown fields preserved; stored master replays and drains without duplicating old rows; stored master + status still drains the buffered screen; a queued record still runs |
| `crates/portuale-agent/tests/units.rs` | fd-store directives, `--job-scope systemd`, `RuntimeDirectory` on the socket unit |
| `packaging/systemd/portuale-agent.service` | `FileDescriptorStoreMax=64`, `FileDescriptorStorePreserve=yes`, `NotifyAccess=main`, `ExecStart=… --job-scope systemd` |
| `packaging/systemd/portuale-agent.socket` | `RuntimeDirectory=portuale` moved here from the service |

Tracked diff: 8 files, 707 insertions, 84 deletions; plus 3 new files
(731 lines). `Cargo.toml`/`Cargo.lock` unchanged: `libc` was already a
dependency and no feature changed. `meta::FORMAT_VERSION` stays 1: the record
shape did not change.

## The fd store

When a job starts, after `meta.json` says `running`, the agent sends
`FDSTORE=1\nFDNAME=job-<id>` with the PTY master attached over
`$NOTIFY_SOCKET` (a pathname or an `@`-prefixed abstract address). When the job
ends, the worker sends `FDSTOREREMOVE=1\nFDNAME=job-<id>`, so the bounded store
does not fill. Without `$NOTIFY_SOCKET` (tests, hand runs) both calls are
no-ops. The message and the name parse are unit-tested; `tests/notify.rs`
delivers a real descriptor over a bound Unix datagram and checks its inode.

On start, socket activation may pass the listener plus stored descriptors.
`listening_socket` looks for `SO_ACCEPTCONN` rather than assuming fd 3, and
matches every other descriptor to `LISTEN_FDNAMES`; a name `job-<id>` becomes a
`StoredJob`, anything else is closed. `FD_CLOEXEC` goes on each kept
descriptor, and `LISTEN_FDS`, `LISTEN_PID` and `LISTEN_FDNAMES` are removed
before either thread starts.

## Startup classification

For every valid job directory, in name order (oldest first):

| Record | Stored fd | `status.json` | Result |
|---|---|---|---|
| `running` | yes | either | adopt: replay + drain, close from the status |
| `running` | no | yes | close with that status (plan's "already exists is closed") |
| `running` | no | no | `orphaned`, reason in `meta.json` and `last_event`, watcher waits for the status |
| `orphaned` | — | yes | close with that status, event says the output was lost |
| `orphaned` | — | no | keep watching for the status |
| `queued` | — | no | requeue and run |
| `done`/`failed`/`cancelled` | — | — | left alone |
| `format_version > 1` | — | — | `orphaned` with the version in the reason; unknown fields preserved in the JSON |

Only one job runs at a time, so only the first stored master is adopted; a
second one is marked orphaned and removed from the store. Leftover stored
descriptors are removed from the store so a bounded store cannot fill.

Reattach: `Emulator::replay(dir, rows, cols)` opens the existing
`lines.dat`/`lines.idx`, the agent feeds all of `pty.raw` through it (rows
already in `lines.idx` are not appended again), then the pump resumes appending
`pty.raw` and feeding the emulator. The wrapper is not a child after a restart,
so the pump treats the appearance of `status.json` as the end marker, drains
for at most 500 ms, and the record is closed with the wrapper's exit.

## Unit tests (host, crate only)

`cargo test --release -p portuale-agent`: 83 tests pass (24 unit incl. the
peer policy, 13 emulator, 2 notify, 7 recovery, 17 runner, 6 socket, 4 units,
10 views), 0 failed; one ignored helper (`root_peer_connect_helper`) is run
by the socket probe under `sudo -n`.

The replay invariant is pinned twice: synthetic bytes in
`tests/emulator.rs::replaying_the_raw_stream_adds_no_line_and_ends_on_the_same_screen`
and the real S0 capture
`LLM/evidence/02.976/emerge-phases.raw` in
`the_real_emerge_capture_replays_without_a_new_row` (48×160): frozen count
unchanged, `contents_formatted` identical, `lines.idx` length unchanged.

## Container probe with systemd

### Recipe

The systemd image (Debian trixie, systemd 257):

```dockerfile
FROM docker.io/library/debian:trixie
RUN apt-get update && apt-get install -y --no-install-recommends systemd systemd-sysv dbus && rm -rf /var/lib/apt/lists/*
CMD ["/sbin/init"]
```

```sh
podman build -t portuale-agent-systemd-test -f Containerfile.systemd .
podman run -d --name pa-s6b --systemd=always --privileged \
    -v /var/tmp/976-s6b-musl:/stage:Z localhost/portuale-agent-systemd-test
podman exec pa-s6b systemctl --version      # systemd 257 (257.13-1~deb13u1)
```

The static musl agent (Alpine 3.24.1 build, rustc 1.96.1):

```sh
mkdir -p /var/tmp/976-s6b-musl/workspace
cp -a Cargo.toml Cargo.lock .cargo crates bin cnf /var/tmp/976-s6b-musl/workspace/
podman run --rm -e CARGO_NET_OFFLINE=true \
    -v /var/tmp/976-s6b-musl/workspace:/stage/workspace:Z \
    -v ~/.cargo/registry:/root/.cargo/registry:ro \
    -v ~/.cargo/git:/root/.cargo/git:ro \
    -w /stage/workspace docker.io/library/alpine:3.24.1 \
    sh -c 'apk add --no-cache rust cargo >/dev/null && \
           cargo build --release --target x86_64-alpine-linux-musl -p portuale-agent'
# Finished release in 6.18s; statically linked; no dynamic section.
# sha256 c1a974239e47bf1e9ccd6c70422c88575fe40c57beaab635674ac8d44faf016d
```

Install into the container:

```sh
podman cp .../portuale-agent pa-s6b:/usr/bin/portuale-agent
podman cp packaging/systemd/portuale-agent.service pa-s6b:/etc/systemd/system/
podman cp packaging/systemd/portuale-agent.socket  pa-s6b:/etc/systemd/system/
podman exec pa-s6b sh -c '
  chmod 0755 /usr/bin/portuale-agent
  groupadd -g 1001 ponte
  mkdir -p /var/lib/portuale-agent/jobs
  systemctl daemon-reload
  systemctl enable --now portuale-agent.socket
  systemctl start portuale-agent.service'
podman exec pa-s6b apt-get install -y --no-install-recommends python3
```

`systemctl status` shows `FD Store: 0 (limit: 64)` and
`ExecStart=/usr/bin/portuale-agent --job-scope systemd`.

The client is one `u32` big-endian length prefix plus JSON; it sets its gid to
`ponte` (the socket is 0660 and the peer check wants that gid) and opens a tail
view with `max_fps=0`, so it reads exactly `View` + the forced `ViewFrame`:

```python
import json, os, socket, struct, sys
SOCKET = "/run/portuale/agent.sock"

def connect(path):
    os.setgid(__import__("grp").getgrnam("ponte").gr_gid)
    sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    sock.connect(path)
    return sock

def send(sock, request):
    payload = json.dumps(request).encode()
    sock.sendall(struct.pack(">I", len(payload)) + payload)

def recv(sock):
    prefix = b""
    while len(prefix) < 4:
        prefix += sock.recv(4 - len(prefix))
    length = struct.unpack(">I", prefix)[0]
    payload = b""
    while len(payload) < length:
        payload += sock.recv(length - len(payload))
    return json.loads(payload)

cmd = sys.argv[1]
sock = connect(SOCKET)
if cmd == "run":
    send(sock, {"type": "run", "argv": ["/bin/sh", "-c", sys.argv[2]],
                "cols": 160, "rows": 48})
    print(json.dumps(recv(sock)))
elif cmd == "get":
    send(sock, {"type": "get", "job": sys.argv[2]})
    print(json.dumps(recv(sock)))
elif cmd == "view":
    send(sock, {"type": "view", "job": sys.argv[2], "anchor": "tail",
                "rows": int(sys.argv[3]) if len(sys.argv) > 3 else 48,
                "max_fps": 0})
    print(json.dumps(recv(sock)))   # View
    print(json.dumps(recv(sock)))   # ViewFrame
```

### `systemctl restart portuale-agent`

Job `1796358109184-0000543-000000`
(`echo start; i=0; while [ $i -lt 100 ]; do i=$((i+1)); echo tick-$i; sleep 0.2; done; exit 7`):

```
--- before restart
get:   state running, total_lines 20
view:  total_lines 21, ticks 18..20
store: NFileDescriptorStore=1          (systemd-analyze fdstore: job-… /dev/pts/ptmx)
--- restart at 1796358113.061, back at 1796358113.074 (main pid 583)
view:  total_lines 26, ticks 23..25     (output produced across the restart)
get:   state running, total_lines 26, last_event "reattached after an agent restart"
store: NFileDescriptorStore=1
...
final: state failed, exit 7, ended_at_ms 1796358129339, total_lines 101
store: 0                                (agent removed the stored fd at the end)
```

The job kept running, a new view showed output written across the restart, the
exit status was recorded, `pty.raw` ends with `tick-100`, and the fd store is
empty again.

### `kill -9` of the agent

Job `1796358596720-0006958-000000`
(`i=0; while [ $i -lt 80 ]; do i=$((i+1)); echo tick-$i; sleep 0.1; done; exit 3`):

```
before: state running, total_lines 40, main pid 6958, NRestarts=0
systemctl kill --signal=SIGKILL --kill-who=main portuale-agent
after:  active, main pid 7069, NRestarts=1
get:    state running, total_lines 46, last_event "reattached after an agent restart"
final:  state failed, exit 3, total_lines 80
store:  0
```

Both required tests are green with the final binary.

### Output written while the agent is down

Job with 10 ms ticks: stopped for 1.5 s, then started.

```
before: total_lines 322
stop:   NFileDescriptorStore=1 (kept: FileDescriptorStorePreserve=yes)
after 1.5 s down: pty.raw size 3142
after start: total_lines 524, last_event "reattached after an agent restart"
view:   total_lines 527, ticks 526..527
pty.raw size now: 5162        (the ~200 ticks written while down were drained)
final:  exit 6, total_lines 3000, store 0
```

### Blocking on a full PTY buffer

Job `while [ ! -f /tmp/flood ]; do sleep 0.05; done; seq 1 100000; echo
finished; exit 0`. The agent was stopped, the marker touched, and the job left
alone for three seconds:

```
down t1 pty.raw=0 status=no
down t2 pty.raw=0 status=no
down t3 pty.raw=0 status=no
start … after: state done, exit 0, total_lines 100001
pty.raw = 688905 bytes
```

Nobody reading the master means the command fills the PTY buffer and stops, like
a frozen terminal; starting the agent drains it and the job finishes. No
timeout was added.

### The stop behaviour, and a bug the probe found

- `FileDescriptorStorePreserve=` needs systemd 254 or newer. The host is 262 and
  the container 257, so the unit sets `yes`: `systemctl stop` keeps the running
  job and its stored master, and the next start reattaches it (the probe above).
  On an older systemd the key is ignored, `stop` flushes the store, the job
  keeps running in its scope, and the restarted agent marks it `orphaned`
  (output lost) because there is no fd to reattach. The unit comment says so.
- While a job keeps running, the entry survives `stop`. **When the PTY's slave
  side closes (the command ended), the manager drops the entry**: watching
  `systemd-analyze fdstore portuale-agent.service` showed the `job-…` entry for
  five seconds while the command waited, and "No file descriptors in fdstore"
  within a second of the command ending. So a command that finishes while the
  agent is down is closed from its `status.json` on the next start, without its
  final screen (`pty.raw` keeps the bytes written before the stop). That is the
  plan's rule for a job whose wrapper wrote an exit status; the output was
  already unreadable, not discarded by the agent.
- The first probe found a real unit bug: `RuntimeDirectory=portuale` on the
  *service* is removed when the service stops, which unlinked
  `/run/portuale/agent.sock` during `systemctl restart`; the socket unit still
  held the listener but the path was gone (`connect: ENOENT`). The directory
  now belongs to the socket unit. Re-verified: the socket file survives
  restart/stop and clients connect again.

## Musl

The Alpine 3.24.1 build of `-p portuale-agent` finished in 6.18 s,
`statically linked`, `readelf -d` has no dynamic section (above). `libc` was
already a dependency and no feature changed; the only new libc use is
`sendmsg`/`SCM_RIGHTS` and `getsockopt(SO_ACCEPTCONN)`.

## Gates (2026-12-04)

Long commands ran through `LLM/tools/scope/scoperun.sh`; logs are under
`/tmp/opencode/`.

| Command | Result |
|---|---|
| `cargo fmt --all --check` | exit 0, no diff |
| `cargo build --release` (default members, agent not among them yet) | `Finished … in 0.09s`, exit 0 |
| `cargo clippy --release --all-targets -p portuale-agent -- -D warnings` | `Finished … in 0.54s`, zero warnings |
| `cargo test --release -p portuale-agent` | 83 pass, 0 failed, exit 0 (one ignored helper run by the root probe) |
| Alpine musl `cargo build --release --target x86_64-alpine-linux-musl -p portuale-agent` (alpine:3.24.1, rustc 1.96.1) | `Finished … in 6.18s`, static, no dynamic section |
| `systemd-analyze verify --man=no` on the units (in `tests/units.rs`, host 262, sanitised group/binary) | exit 0 |
| units loaded by the systemd 257 container | active, `FD Store: 0 (limit: 64)` |

No merge-path change, so the glibc+bash merge gate does not apply. The pmtest
suite was not touched.

## Against the brief

1. **fd store**: `FileDescriptorStoreMax=64`, `NotifyAccess=main`,
   `FDSTORE=1\nFDNAME=job-<id>` with the master over `SCM_RIGHTS`, removal when
   the job ends; systemd version checked (host 262, container 257 ≥ 254) and
   `FileDescriptorStorePreserve=yes` set, with the older-systemd behaviour
   documented in the unit.
2. **Startup reattach**: listener identified by `SO_ACCEPTCONN`, jobs by
   `LISTEN_FDNAMES=job-<id>`, activation variables removed before threads;
   `Emulator::replay` + `pty.raw` feed + resumed drain; status file watched, not
   `waitpid`.
3. **Orphans**: running with no fd and no status → `orphaned` (reason in
   `meta.json`, `last_event` in `list`/`get`), watcher closes it when the status
   appears; a status that already exists closes the record on startup.
4. **Format version**: `format_version` read from the raw JSON; newer is
   orphaned with the version in the reason and unknown fields preserved;
   `FORMAT_VERSION` stays 1.
5. **While down**: output blocks on a full buffer and is drained on start;
   recorded in the probe above; no timeout added.

## Review fixes

Two Important findings from the coordinator's review of the first S6b pass
(committed as `f66adfd1`; these fixes are uncommitted on top).

### Finding 1 — an adopted job could not be cancelled

`run_adopted` cleared `state.master` immediately after spawning the pump
thread, before `reader.join()`. `Runner::cancel` needs `state.master`, so for
the rest of an adopted job's life `cancel` returned `JobNotRunning` while `get`
said `running`: after any restart the job was unstoppable (and `^C` is the only
stop in v0).

**Fix:** join the pump first (it ends when `status.json` appears or the slave
closes), then clear `state.master` and take `cancel_requested`, exactly as
`attempt` does for a fresh job. The master stays reachable for the job's whole
life.

**Test:** `tests/recovery.rs::an_adopted_job_can_be_cancelled_and_records_the_trap`.
A stored-master job whose command installs a `SIGINT` trap (`touch ready;
trap 'echo fired >> log; exit 130' INT; …`) is adopted; the test retries
`cancel` until the reattach has registered the master, then asserts the job
ends `Cancelled`, exit 130, and the trap log has exactly one line.

### Finding 2 — a root ponte was refused by the peer check

`auth.rs::authorize` compared only `SO_PEERCRED`'s single effective gid with
the `ponte` gid. Root (today's unit's uid) was refused, and so was a user with
`ponte` only as a supplementary group, although the 0660 `root:ponte` socket
admits both.

**Fix:** `admitted(uid, gid, group)` admits a peer when its **uid is 0** or its
**effective gid is the ponte gid**. The module says `SO_PEERCRED` exposes no
supplementary groups, so a non-root client must have `ponte` as its effective
gid (the ponte service's `User=`/`Group=`, or `sg ponte`); when the group cannot
be resolved only root is admitted. The refusal message now names the uid, gid
and expected group.

**Tests:**
`auth.rs::root_is_admitted_whatever_its_effective_group`,
`auth.rs::a_non_root_peer_with_the_ponte_gid_is_admitted`,
`auth.rs::a_non_root_peer_with_another_gid_is_refused` cover the policy
deterministically.
`tests/socket.rs::the_unix_authoriser_admits_root_and_the_ponte_gid` keeps the
non-root wrong-gid and missing-group refusals, and probes a **real** root peer:
the test binds a socket, starts the ignored `root_peer_connect_helper` in the
same test binary with `sudo -n`, accepts the connection, and asserts the
authorizer admits the kernel's `SO_PEERCRED` uid 0 whatever the configured
group. If `sudo -n` is unavailable the probe prints that it was skipped; the
policy unit tests above still run.

**Container:** the systemd 257 container probe was re-built and re-run for the
adopted-cancel path with the fixed binary:

```
run 'trap "echo fired >> /tmp/trap.log; exit 130" INT; echo ready;
     while :; do sleep 0.05; done'          # job 1796361776516-0000369-000000
before restart:  state running, total_lines 1, NFileDescriptorStore=1
systemctl restart portuale-agent
after restart:   state running, last_event "reattached after an agent restart"
cancel:          {"result":"cancel", …, "state":"running"}
final:           state cancelled, exit 130, ended_at_ms 1796361781267
trap log:        "fired" (one line)
store:           0
```

The restart/`kill -9` probes from the first pass were not re-run a second time;
the only code that changed since them is the master lifetime in `run_adopted`
and the peer policy, and the adopted-cancel probe exercises the former in the
same systemd environment.

## Concerns / notes for the coordinator

- **Alpine has no systemd package** (checked 3.20, 3.21, 3.22, 3.24), so the
  container host is Debian trixie/systemd 257 and the binary is the static
  Alpine/musl build. The required restart and `kill -9` probes did run; only the
  distro of the systemd host differs from the brief.
- **`FileDescriptorStorePreserve=yes` needs systemd ≥ 254.** Older managers
  ignore the key: `stop` flushes the store, the job keeps running in its scope,
  and the next start marks it `orphaned` (no output). This is documented in the
  unit; there is no way to keep the fd on an older manager.
- **A command that ends while the agent is down loses its final screen**: the
  manager drops the stored descriptor as soon as the PTY's slave closes, so the
  new agent closes the record from `status.json` (the plan's rule) and
  `pty.raw` only has what was written before the stop. Observed and recorded
  above.
- **Queued records are requeued on startup** (the brief only requires running
  records). This also means the CLI `run` subcommand performs recovery on its
  jobs directory, so it can pick up a queue left by an earlier server.
- **Reattach replays all of `pty.raw`**, so a restart after a very large log is
  O(log size) before the pump resumes; the plan asks for replay, so this is
  accepted rather than streamed from an offset.
- Only one stored master is adopted (v0 runs one job at a time); extra stored
  descriptors are orphaned and removed. `notify::store_master` failure only logs
  to stderr: the job runs, but a restart would orphan it.
- The multi-descriptor activation path is covered by the container probe and by
  `Runner::adopt` tests, not by a host binary test with two inherited fds; the
  existing `the_binary_takes_an_inherited_listening_socket` still covers
  `LISTEN_FDS=1` without `LISTEN_FDNAMES`.
- **The peer check is root or the effective `ponte` gid.** `SO_PEERCRED` does
  not expose supplementary groups, so a non-root client must run with `ponte`
  as its effective gid (the ponte unit's `User=`/`Group=`, or `sg ponte`);
  membership only in a supplementary group is not visible and is refused. Root
  is admitted even when the `ponte` group cannot be resolved. The real root
  probe needs passwordless `sudo -n`; when it is unavailable the probe prints a
  skip, while the policy unit tests always run.

**Status: DONE_WITH_CONCERNS**
