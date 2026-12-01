# crates/portuale/src/portageq/jobs.rs
`portageq jobs`, the reader of observability snapshots.

## module
- Backlog #862 S7. Portage `bin/portageq:222-250` and `lib/_emerge/_observability.py` (`read_snapshots`, `format_snapshots`, `missing_feature_hint`, `status_dir`, `_snapshot_is_live`). Snapshots are `<EPREFIX>/run/portage/emerge-<pid>.json` (and `.sock`, one JSON line); accepted only when `emerge_pid` is a positive integer equal to the pid in the file name and that process exists. Sockets first (0.5 s), file as fallback, sorted by pid.
- No JSON crate is in the workspace: a small parser and a `json.dumps(sort_keys, indent=2)` printer live here (numbers keep their source text). `resources` (cgroup counters) are not rendered (residue).
- The hint goes to stderr only when nothing was read and `observability` is not in this configuration's FEATURES; exit 0 always. The writer side (`mrg` publishing snapshots) is not written yet (slice S8 of the plan).
