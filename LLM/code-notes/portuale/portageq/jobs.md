# crates/portuale/src/portageq/jobs.rs
`portageq jobs`, the reader of observability snapshots.

## module
- Backlog #862 S7. Portage `bin/portageq:222-250` and `lib/_emerge/_observability.py` (`read_snapshots`, `format_snapshots`, `missing_feature_hint`, `status_dir`, `_snapshot_is_live`). Snapshots are `<EPREFIX>/run/portage/emerge-<pid>.json` (and `.sock`, one JSON line); accepted only when `emerge_pid` is a positive integer equal to the pid in the file name and that process exists. Sockets first (0.5 s), file as fallback, sorted by pid.
- No JSON crate is in the workspace: a small parser and a `json.dumps(sort_keys, indent=2)` printer live here (numbers keep their source text). `resources` (cgroup counters) are rendered since #925 S2 (`format_resources`); the object stays optional and unforged — nothing is added when a snapshot lacks it.
- The hint goes to stderr only when nothing was read and `observability` is not in this configuration's FEATURES; exit 0 always.

## writer
- The writer is `portageq/monitor.rs` (`Monitor`: file and socket together, socket-first reader untouched), hooked from `pretend/merge_run.rs`; counters, task rows and phase are reported by the scheduler and the phase runner (see `monitor.md`).

## resolve-time line
- `format_snapshots` prints one more line under `emerge[<pid>]: ...` when the
  snapshot has a `resolve` object:
  `  resolving: <phase>, <nodes> packages, <deps> dependencies, backtrack <restarts>/<max_restarts>`.
  A snapshot without the key (an older portuale, or a merge-time snapshot)
  prints exactly as before. The counts go through the same `count` helper as
  the job counters; `phase` is the string the writer put there.

## fn run_status
- S1 wiring for `emerge --status` (backlog #930): the viewer half of the S7 reader. Nothing read and no `observability` in this configuration's FEATURES means empty stdout, the hint on stderr, exit 1; otherwise the table (or the `--json` list) on stdout, exit 0. Oracle: `LLM/evidence/02.930/S0-host-emerge-status.md` (idle capture: empty `status-idle.stdout`, the 126-byte hint line in `status-idle.stderr` with its newline included, rc 1) and its cited source (`lib/_emerge/main.py:1294-1314`, the hint branch; `lib/_emerge/_observability.py:399-417`, the hint rule; `:365-367`, the empty-table text). The reader rule (`jobs`: exit 0 always, stdout never empty under `--json`) is untouched; the exit-1-on-hint ruling lives only here.

## fn read_resources (cgroup reader, unwired)
- Backlog #925 S1. `portageq/cgroup.rs` reads one build cgroup's v2 accounting (`cpu.stat` usage_usec, `memory.*`, `io.stat` rbytes/wbytes sums) mirroring `cgroup.py::read_stats`; every counter optional, unreadable resolves to an absent object, never an error. Declared via `#[path]` in `jobs.rs` (single-line declaration fails `fmt --check`, hence the attribute form). Own notes: `portageq/cgroup.md`. `read_resources` carries `#[allow(dead_code)]` until the writer publishes per-task rows (#951): S2 wired only the rendering half, and `monitor.rs` still emits `tasks: []`, so no task exists to carry the object.

## resources rendering (S2)
- `format_snapshots` appends Portage's `  [<pairs>]` suffix to a task line whenever the task's `resources` object holds a known counter. Source of truth: `lib/_emerge/_observability.py` `format_resources` (`:343-356`), `_RESOURCE_FIELDS` (`:331-341`, order and labels), `format_snapshots`' append (`:383-387`), `_format_cpu`/`average_parallelism` (`:306-330`), and `lib/portage/util/human_readable.py` `bytes_to_human` (`:7`). Grounding capture with the pinned 3.0.83 checkout, byte-identical `portageq jobs` vs real `format_snapshots`: `LLM/evidence/02.925/S2-format-oracle.md`.
- `cpu_usec` renders `"{seconds:.2}s"` plus `" ({parallelism:.2}x)"` only when `build_elapsed` is a positive number (the quotient is meaningless otherwise); every other counter goes through `human_bytes` (`B/KiB/MiB/GiB/TiB/PiB`, two decimals, space before the unit). Values are read with `Json::as_f64`, so a non-numeric or non-object `resources`, an empty object, and an absent key all render nothing; a zero counter still renders (an actual measurement). `build_elapsed` is read from the task, never invented.
- The writer side is unchanged by S2: it emits no task rows yet, so `mrg` with `FEATURES="observability cgroup"` publishes `tasks: []` even unprivileged (captured in the same evidence file). Wiring `read_resources` into per-task rows is #951's job.
