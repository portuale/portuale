# crates/portuale/src/portageq/jobs.rs
`portageq jobs`, the reader of observability snapshots.

## module
- Backlog #862 S7. Portage `bin/portageq:222-250` and `lib/_emerge/_observability.py` (`read_snapshots`, `format_snapshots`, `missing_feature_hint`, `status_dir`, `_snapshot_is_live`). Snapshots are `<EPREFIX>/run/portage/emerge-<pid>.json` (and `.sock`, one JSON line); accepted only when `emerge_pid` is a positive integer equal to the pid in the file name and that process exists. Sockets first (0.5 s), file as fallback, sorted by pid.
- No JSON crate is in the workspace: a small parser and a `json.dumps(sort_keys, indent=2)` printer live here (numbers keep their source text). `resources` (cgroup counters) are not rendered (residue).
- The hint goes to stderr only when nothing was read and `observability` is not in this configuration's FEATURES; exit 0 always. The writer side (`mrg` publishing snapshots) is not written yet (slice S8 of the plan).

## writer landed
- The writer has since landed in `portageq/monitor.rs` (`Monitor`: file+sock
  together, socket-first reader untouched), hooked from
  `pretend/merge_run.rs`. The "not written yet" line above is history.

## fn read_resources (cgroup reader, unwired)
- Backlog #925 S1. `portageq/cgroup.rs` reads one build cgroup's v2 accounting (`cpu.stat` usage_usec, `memory.*`, `io.stat` rbytes/wbytes sums) mirroring `cgroup.py::read_stats`; every counter optional, unreadable resolves to an absent object, never an error. Declared via `#[path]` in `jobs.rs` (single-line declaration fails `fmt --check`, hence the attribute form). `read_resources` carries `#[allow(dead_code)]` until the S2 wiring removes it.
