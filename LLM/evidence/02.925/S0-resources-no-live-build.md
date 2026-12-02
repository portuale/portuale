# 02.925 S0 — cgroup `resources` object: oracle grounding (no live build)

Date: 2026-12-01. Recorder: Wave-0 capture-only agent (no product code changed).
Plan: `LLM/02.925-cgroup-resources.opus.md`. Binary/commit context: WT HEAD =
MAIN HEAD = `0d95c4af`; host Portage 3.0.83 at `MAIN/3rdparty/portage`.

## Why there is no live `emerge-<pid>.json` in this directory

A live capture needs a real Portage build with `FEATURES="cgroup observability"`.
That was not possible in this environment, for two independent reasons:

1. **Unprivileged.** `id` → `uid=1000(vivo)`; `/sys/fs/cgroup` is cgroup2fs
   (the host HAS cgroup v2: `cgroup.controllers` = `cpuset cpu io memory hugetlb
   pids rdma misc dmem`) but a write probe fails (`touch .../test_write_check:
   Permission denied`). Portage's `CgroupManager.setup()` (`portage/util/
   cgroup.py`) must `makedirs` its `emerge-<pid>` leaf and enable
   `cgroup.subtree_control`; unprivileged it returns `False` and no counters
   are ever collected. The plan anticipates exactly this ("Root-only; degrade
   silently unprivileged").
2. **Capture-only scope.** Running a real `emerge` build on the host would
   mutate the host system and take many minutes; the oracle source below is
   the next-best ground truth and is sufficient for the S1 reader module,
   which the plan already says is unit-tested with hand-written cgroup
   fixture dirs.

So S1 proceeds **unit-test-only with hand-written cgroup fixture files**
(the plan's STOP branch), and this file is the field-name/unit record S1
must conform to.

## Oracle source (all paths relative to `MAIN/3rdparty/portage`)

### Collector: `lib/portage/util/cgroup.py` — `read_stats(path)` (~:380)

Reads one leaf cgroup dir; returns `None` if the cgroup is gone. Keys —
"any may be absent depending on kernel/controllers":

| snapshot key        | cgroup file(s)                                   | unit / meaning                              |
|---------------------|--------------------------------------------------|---------------------------------------------|
| `cpu_usec`          | `cpu.stat` → `usage_usec`                        | microseconds of CPU time                    |
| `mem_current`       | `memory.current`                                 | bytes (current)                             |
| `mem_peak`          | `memory.peak`                                    | bytes (peak; kernel ≥ 5.19)                 |
| `mem_swap_current`  | `memory.swap.current`                            | bytes (current swap)                        |
| `mem_swap_peak`     | `memory.swap.peak`                               | bytes (peak swap; kernel ≥ 6.5)             |
| `mem_zswap_current` | `memory.zswap.current`                            | bytes (current zswap)                       |
| `io_read_bytes`     | `io.stat`, per-device `rbytes=` summed           | bytes read, all devices                     |
| `io_write_bytes`    | `io.stat`, per-device `wbytes=` summed           | bytes written, all devices                  |

Non-numeric `memory.*` reads as `"max"` → treated as absent (`_read_int`
returns None). `io.*` present only if at least one device line had an
`rbytes`/`wbytes` field ("no I/O at all is a fact about the build, not a
missing measurement" — a zero-valued counter IS rendered).

Hierarchy: `CgroupManager` builds `root/emerge-<pid>/<cpv>` (`_leaf_path`);
the emerge-level cgroup isolates one invocation's accounting; leaves are
destroyed when the build finishes (`destroy`), so counters are frozen
before the cgroup disappears.

### Freeze: `lib/_emerge/_observability.py` — `freeze_resources` (~:196)

Drops the transient fields that "stop meaning anything once the build is
over": `mem_current`, `mem_swap_current`, `mem_zswap_current`
(`_TRANSIENT_RESOURCE_FIELDS`). Peaks and monotonic totals (`cpu_usec`,
`mem_peak`, `mem_swap_peak`, `io_*`) survive into the snapshot. Returns
`None` (→ no `resources` object at all) when nothing survives.

### Wire-in: `build_snapshot` (~:124–164)

Per-task: `entry["resources"] = frozen_res` (≈:160); while the build is
still running, the live `cgroup.read_stats(cpv)` is attached instead
(≈:161–164). So the S1 reader must accept the object being ABSENT
(unprivileged / feature off / frozen-empty) — never fail the merge.

### Display: `_RESOURCE_FIELDS` + `format_resources` (~:332–353)

Rendered as `  [<pairs>]` appended to the task line (~:383–387), pairs
joined with `", "`:

| key                | label    | formatter                                              |
|--------------------|----------|--------------------------------------------------------|
| `cpu_usec`         | `CPU`    | seconds (`cpu_usec/1e6`, 2dp) + ` (Nx.xx parallel)` iff `build_elapsed` known and > 0 |
| `mem_current`      | `Mem`    | human bytes                                            |
| `mem_peak`         | `MaxMem` | human bytes                                            |
| `mem_swap_current` | `Swap`   | human bytes                                            |
| `mem_swap_peak`    | `MaxSwap`| human bytes                                            |
| `mem_zswap_current`| `ZSwap`  | human bytes                                            |
| `io_read_bytes`    | `I/O R`  | human bytes                                            |
| `io_write_bytes`   | `I/O W`  | human bytes                                            |

Example shape (constructed from the formatter, not a live build):
`  [CPU: 12.34s (2.10x), MaxMem: 1.2G]`.

> **S2 correction (2026-12-02):** the true 3.0.83 bytes are
> `  [CPU: 12.34s (2.10x), MaxMem: 1.20 GiB]` — `_format_cpu` has no
> `parallel` word and `bytes_to_human` prints two decimals plus a space
> before the binary unit. See `S2-format-oracle.md` in this directory.

## What S1 must match

1. Key names and units exactly as in the `read_stats` docstring table above.
2. Optional-object schema: object present only when at least one
   non-transient counter exists; task line gains the `  [...]` suffix only
   when the object is non-empty.
3. Reader never blocks/fails: single readdir-style reads, skip-on-error,
   unprivileged → object absent, one debug line max (plan Global
   Constraints).
