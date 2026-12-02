# 02.925 S2 — `resources` rendering: oracle and end-to-end captures

Date: 2026-12-02. Reader: the S2 slice (`portageq/jobs.rs` rendering only).
Plan: `LLM/02.925-cgroup-resources.opus.md`; field/unit spec: the S0 record
`S0-resources-no-live-build.md` in this directory. Portage 3.0.83, pinned
checkout `3rdparty/portage` (identical to host `/usr/lib/python3.14`).

## Why there is still no live `resources` object in this directory

Unchanged from S0: a live object needs a real build running in a cgroup
leaf, and this host is unprivileged (`/sys/fs/cgroup` has no writable
`portage` subtree; `ls -d /sys/fs/cgroup/portage` → "No such file or
directory"). S2 is the reader half: it renders the optional object when a
producer puts one in the snapshot. The captures below therefore exercise
(a) real Portage's formatter as the oracle and (b) real Portage's writer
output read back by portuale's binary.

## Oracle: real `format_resources` (`lib/_emerge/_observability.py:343`)

`cpu_usec` is rendered by `_format_cpu` (`:317-322`): `f"{cpu_s:.2f}s"` plus
`f" ({parallelism:.2f}x)"` when `build_elapsed` is known and `> 0`, where
`parallelism = (cpu_usec/1e6) / build_elapsed`. Every byte counter goes
through `bytes_to_human` (`lib/portage/util/human_readable.py:7`):
binary units `B, KiB, MiB, GiB, TiB, PiB`, `f"{size:.2f} {unit}"`. Pairs are
joined with `", "` in `_RESOURCE_FIELDS` order (`:331-341`) and appended by
`format_snapshots` as `"  [{pairs}]"` (`:383-387`).

Command (pinned checkout, so the oracle is the repo's 3.0.83):

```
cd 3rdparty/portage/lib && PYTHONPATH=. python3 - <<'PY'
from _emerge._observability import format_resources, format_snapshots, freeze_resources
...
PY
```

Captured output (Python `repr` of the returned string):

| counters (build_elapsed) | `format_resources` |
|---|---|
| full set (5.876190476190476) | `'CPU: 12.34s (2.10x), Mem: 1.00 MiB, MaxMem: 1.20 GiB, Swap: 0.00 B, MaxSwap: 256.00 MiB, ZSwap: 128.00 KiB, I/O R: 0.00 B, I/O W: 2.00 GiB'` |
| cpu only (None) | `'CPU: 12.34s'` |
| cpu, elapsed 0 | `'CPU: 12.34s'` |
| zero I/O (1.0) | `'I/O R: 0.00 B, I/O W: 0.00 B'` |
| cpu/mem_peak/io (1.0) | `'CPU: 1.50s (1.50x), MaxMem: 2.00 KiB, I/O R: 1.00 KiB, I/O W: 1023.00 B'` |

Freeze rule (`freeze_resources`, `:196`): transient `mem_current`,
`mem_swap_current`, `mem_zswap_current` are dropped; only-transient input
returns `None` (`frozen-transient-only → None`), mixed input keeps the rest
(`{'cpu_usec': 5, 'mem_peak': 2}`).

Zero-valued counters render because the kernel did report them ("no I/O at
all is a fact about the build"); an empty or absent object renders nothing,
so the task line gains no suffix.

## Correction to the S0 example

`S0-resources-no-live-build.md` illustrates the shape as
`  [CPU: 12.34s (2.10x parallel), MaxMem: 1.2G]`. The real 3.0.83
formatters give `  [CPU: 12.34s (2.10x), MaxMem: 1.20 GiB]`: there is no
`parallel` word in `_format_cpu`, and `bytes_to_human` emits two decimals
with a space before the binary unit. S2 follows the source, not the
illustration; the S0 field table itself ("seconds, 2dp" / "human bytes")
is unchanged and correct.

## End-to-end A: real Portage writer → portuale reader (byte-identical)

A snapshot is written exactly as Portage's writer does it — `json.dump(...,
sort_keys=True, indent=2)` of a `build_snapshot`-shaped dict, whose task
`resources` come from `freeze_resources` of a live-shaped `read_stats`
dict — under a scratch `EPREFIX/run/portage/emerge-<pid>.json`, with a live
pid in both the file name and `emerge_pid`. Real `format_snapshots` and
portuale's `portageq jobs` are then diffed.

```
---- real Portage format_snapshots ----
emerge[1652062]: 1 running, 3/5 done, 0 failed
  dev-libs/foo-1.0                              compile        12s  [CPU: 12.34s (2.10x), MaxMem: 1.20 GiB, MaxSwap: 256.00 MiB, I/O R: 0.00 B, I/O W: 2.00 GiB]
  dev-libs/bar-1.0                              merge           2s
---- portuale portageq jobs (rc 0 , stderr '' ) ----
emerge[1652062]: 1 running, 3/5 done, 0 failed
  dev-libs/foo-1.0                              compile        12s  [CPU: 12.34s (2.10x), MaxMem: 1.20 GiB, MaxSwap: 256.00 MiB, I/O R: 0.00 B, I/O W: 2.00 GiB]
  dev-libs/bar-1.0                              merge           2s
byte-identical: True | rc 0: True
---- portuale --json keeps the optional object ----
has resources: True | has cpu_usec: True | has schema 1: True
```

The second task carries `resources: {}` and gets no suffix; `Mem`/`Swap`/
`ZSwap` are absent because `freeze_resources` dropped them (the object in
the file holds only the surviving counters — see `freeze_resources` above).

## End-to-end B: `mrg` on a fixture build, `FEATURES="observability cgroup"`

Command shape (scratch config root = `fixtures/`, scratch root/tmp/eprefix):

```
PORTAGE_CONFIGROOT=$PWD/fixtures ROOT=…/root PORTAGE_TMPDIR=…/tmp \
EPREFIX=…/eprefix DISTDIR=…/dist FEATURES="observability cgroup noclean" \
./target/release/portuale emerge --oneshot --nodeps --quiet dev-libs/envdreload-a
```

Captured mid-run (poll for the status file, then read it):

```
{
  "emerge_pid": 1651272,
  "jobs": { "completed": 0, "failed": 0, "max": 0, "running": 0, "total": 0 },
  "schema": 1,
  "tasks": [],
  "timestamp": 1796213992.6330557,
  "type": "snapshot"
}
--- mid-run portageq jobs stdout:
emerge[1651272]: 0 running, 0/0 done, 0 failed
--- mid-run portageq jobs stderr:
(empty)
--- merge rc=0; run dir empty afterwards; /sys/fs/cgroup/portage does not exist
```

So `cgroup` on an unprivileged host: no cgroup leaf, no `resources` object,
no stderr, the merge succeeds and cleans up — the plan's "degrade silently"
requirement. **No task row is published at all** (`tasks: []`): the writer
shell from #929 S1 still carries no per-task rows, which is backlog #951
("observability snapshots carry no tasks, counters or phase"). A `  [...]`
suffix is a per-task rendering, so the positive form of the plan's S2 item
2 ("`mrg` … on a fixture build shows the suffix") cannot be produced by
`mrg` until #951 wires task rows; end-to-end A is the same reader path with
the task row supplied by Portage's writer.

## What S2 pins in Rust

`portageq::command_tests::jobs_formats_resources_suffix` (exact bytes from
the `full`-style row above: `CPU: 12.34s (2.10x)`, `MaxMem: 1.20 GiB`) and
`jobs_omits_resources_when_absent` (an empty object and a missing key both
leave the line unchanged, rc 0, empty stderr).
