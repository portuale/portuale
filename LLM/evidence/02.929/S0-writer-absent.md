# 02.929 S0 — observability writer status: ABSENT in this tree

Date: 2026-12-01. Recorder: Wave-0 capture-only agent (no product code changed).
Plan: `LLM/02.929-observability-sock.opus.md`. Tree: WT HEAD = `0d95c4af`.

## Verdict: 02.862 S8 (status-file writer) has NOT landed

No code in this tree writes `emerge-<pid>.json`, binds `emerge-<pid>.sock`,
or implements a monitor/snapshot writer:

- `grep -rn "emerge-" crates/portuale/src/` (excluding tests/doc-comments and
  the reader's own `strip_prefix("emerge-")` at `portageq/jobs.rs:240`):
  **no write-side hit**. The only `emerge-…` references are the READER side
  (`status_dir`, `path_pid`, `read_snapshots`, `read_socket`) plus the
  pre-existing `--status` acceptance rows.
- `grep -rn "struct Monitor|fn write_snapshot|snapshot" crates/portuale/src/
  mrg.rs` → no monitor, no snapshot writer, no `observability` write path
  in `mrg.rs`. `crates/portuale/src/portageq/jobs.rs` is **reader-only**:
  `parse_json`, `read_socket`, `read_snapshots`, `format_snapshots`,
  `jobs` — there is no `write_*`, no `Monitor`, no socket bind.
- Per the plan's [BLOCCA]: **S0 records the absence, and the plan ships
  file+sock together.** The S1 server slice must build BOTH the
  `emerge-<pid>.json` file writer AND the `emerge-<pid>.sock` server
  (reader untouched).

## S7 reader framing re-verified (the STOP condition is discharged)

`portageq/jobs.rs` `read_socket` (~:266–273): `UnixStream::connect`,
`set_read_timeout(0.5s)`, `BufReader.read_line`, `parse_json(&line)` —
i.e. **one snapshot per connection, newline-delimited JSON**, exactly the
framing the plan's S1 server must speak. No plan fix needed; do NOT edit
the reader.

## Run-directory confirmation (already decided by owner 2026-12-01)

Portage's `/run/portage` path only (`status_dir` → `PORTAGE_RUN_PATH`);
unprivileged `mrg` warns once and degrades silently (S8 safe default
stands; no `$XDG_RUNTIME_DIR` fallback). Nothing to capture here beyond
recording the decision, which the plan already carries.

## What S1 must build (file + socket together)

1. `Monitor` (or equivalent) lifecycle in the merge path: create/update/
   remove `emerge-<pid>.json` AND bind/serve/remove `emerge-<pid>.sock`
   (one snapshot per connection, newline-delimited JSON, same `Snapshot`
   struct/schema as the file).
2. Stale-socket handling on next run (unlink/replace), 0644/0755-equivalent
   socket-dir permissions, unwritable-run-path degrades once (shared with
   the file path).
3. Merge-path justification in the commit: grep the hook call sites and
   state whether the socket lifecycle sits outside `run_build_scheduler`
   (`emerge_build/scheduler.rs:798`); scheduler-reached lines take the
   full L1 + glibc+bash gate in Wave 3.
