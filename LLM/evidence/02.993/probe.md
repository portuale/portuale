# 02.993 Task 4 — the systemd kill probe

Plan: [`../../02.993-agent-protocol-kill-input-events.opus.md`](../../02.993-agent-protocol-kill-input-events.opus.md),
Task 4 Step 1. Owner go-ahead 2026-12-06 (run both remaining probes). The unit
tests cannot reach the systemd scope, so this is the only proof of the
`kill`-in-merge refusal under `--job-scope systemd`.

## Provenance

| Item | Value |
|---|---|
| portuale | `c6504aca` (`main`, the 2026-12-05 batch merge) |
| binaries | static musl x86_64 from the workspace, `portuale` sha256 `bd520cd8ba2016736e32573205951eb3a2cb12f0aba2171b368c6a370dc1f8b6`, `portuale-agent` `0239822c85720beb025a2345d98f95b0f3dac79c8b508a4c4650050f46ba8652` |
| container | `localhost/portuale-probe-systemd` from `debian:trixie` + systemd 257, `--systemd=always --privileged` |
| root | `/var/tmp/993-root`, a copy of `/pmtest/var` with `.p980kill-hold` present |
| env | `PORTAGE_CONFIGROOT=/pmtest`, `ROOT=/var/tmp/993-root`, `PORTAGE_TMPDIR=/var/tmp/993-tmp`, `DISTDIR=/pmtest/distfiles` |
| agent | `/usr/bin/portuale-agent --job-scope systemd --allow-root-shell` |

The fixture `dev-libs/p980kill-1.0` (pmtest, uncommitted at probe time) touches
`.p980kill-preinst` at the start of `pkg_preinst` and sleeps 20 s, so the merge
window is deterministic and longer than a client round trip.

## The merge case

```
run  /usr/bin/portuale emerge -1 =dev-libs/p980kill-1.0
{"result": "run", "job": "1796517600873-0000118-000002"}
marker after 1 s
kill ...
{"result": "error", "error": "refused", "reason": "job is merging a package; use cancel"}
```

The job's scope existed while the refusal was answered:

```
portuale-job-1796517600873-0000118-000002.scope  loaded active running
  [systemd-run] /usr/bin/portuale-agent job-exec ... -- /usr/bin/portuale emerge --ignore-default-opts -1 =dev-libs/p980kill-1.0
```

The same job then finished its merge:

```
{"result": "get", "job": {"state": "done", "exit": 0, "last_event": "exit 0", ...}}
/var/tmp/993-root/var/db/pkg/dev-libs/p980kill-1.0
/var/tmp/993-root/usr/share/p980kill/payload.txt
```

The agent learns the merge state from the `merge_start`/`merge_done` events the
runner watches; the S0 STOP note (`s0-merge-detection.md`) predates those
events, and this run is the end-to-end proof of the implemented mechanism.

## The kill that is allowed

A root-shell job is not a merger:

```
run /bin/bash -l                  -> {"result": "run", "job": "...000003"}
kill ...000003                    -> {"result": "kill", "job": "...000003", "state": "running"}
get  ...000003                    -> {"state": "cancelled", "last_event": "killed"}
```

The journal shows the root shell's audit line: `portuale-agent: root shell
started by 0`.

## An environment fact from the first attempt

The first run's merge completed (VDB and payload) but exited 1 at `postinst`:
`__save_ebuild_env failed` because the minimal Debian image has no `bzip2`
(`${PORTAGE_BZIP2_COMMAND}` → 127). `bzip2` was installed and the root reset;
the run above is the clean one. Raw first run:
`/var/tmp/opencode/993-probe-first-bzip2-missing/`.

## Gate

The code was covered by the batch tail gate (`/var/tmp/opencode/gate-batch-4.log`:
workspace 5132 passed / 0 failed, contract 5230 passed / 0 failed). This probe
adds evidence only; no separate gate was re-run.

Raw captures: [`probe-raw/`](probe-raw/) (run JSON, scope listing, get log,
VDB/payload listing, shell kill, audit).
