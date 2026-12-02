# 02.930 S0 — host `emerge --status` viewer-shape evidence

Date: 2026-12-01. Recorder: Wave-0 capture-only agent (no product code changed).
Plan: `LLM/02.930-emerge-status.opus.md`. Host: Portage 3.0.83
(`Portage 3.0.83 (python 3.14.10-final-0, ...)`).
Owner decision (already recorded in plan, 2026-12-01): **(a) observability
viewer** — S1 wires `--status` to the `portageq jobs` reader. This file is
the viewer-shape evidence S1 must match.

## Idle capture (no running emerge)

```
$ emerge --status >stdout 2>stderr; echo rc=$?
```
- stdout: EMPTY (0 bytes).
- stderr (126 bytes + newline):
  `Nothing to report. Note that emerge only publishes status when it is started with FEATURES="observability"; see make.conf(5).`
- exit code: **1**.

Raw bytes preserved in `status-idle.stdout` (empty) and
`status-idle.stderr` (the hint line) beside this file.

Grounding in oracle source (`MAIN/3rdparty/portage`):

- `lib/_emerge/main.py:1294-1314` (`myaction == "status"`): reads snapshots
  via `_observability.read_snapshots(EPREFIX)`; if `missing_feature_hint`
  returns a hint → **writes it to stderr, returns 1**; else writes
  `format_snapshots(...)` to stdout, returns `EX_OK` (0).
- `lib/_emerge/_observability.py:399-417` (`missing_feature_hint`): hint
  exists ONLY when nothing was read (feature applies to the emerge being
  observed, not the observer); returns None when snapshots exist OR when
  this configuration's FEATURES contains `observability`.
- Empty-snapshot table text (for the FEATURES-on-but-idle case, NOT
  observed live): `format_snapshots` with no snapshots returns
  `"No emerge processes are currently running.\n"` (:365–367) — S1's
  `status_shows_no_processes_when_idle` test must decide, against THIS
  sentence, which idle text portuale prints in each case
  (hint-text rule already lives in portuale's S7 reader:
  `crates/portuale/src/portageq/jobs.rs:17` carries the hint byte-for-byte,
  and `jobs()` prints it when snapshots are empty and FEATURES lacks
  `observability`).
- Task-line shape with resources (for the live case, from source not a
  live run): `  {cpv:<45} {phase:<10} {elapsed:>7}` + optional
  `  [{CPU: …, MaxMem: …, …}]`, header
  `emerge[{pid}]: {running} running, {completed}/{total} done, {failed} failed`.

## With-a-running-emerge leg: NOT STAGED (recorded, with reason)

- `/run/portage/` does not exist; no emerge process is running (`pgrep`
  clean); host `make.conf` has no `observability` in FEATURES.
- Staging it would require root (creating `/run/portage`, enabling the
  feature) plus a real host build — out of scope for a capture-only wave
  and disproportionate to the decision, which the owner already made.
- S1's `status_lists_a_live_snapshot` test covers the live shape with a
  fake run path instead (plan S1.1), which is faithful: the viewer prints
  whatever the S7 reader returns.

## Acceptance line numbers re-verified (plan S0.1)

- `crates/portuale/src/mrg.rs:196` → `long: "--status"` inside
  `Opt { id: "status", ... }` (still current).
- `crates/portuale/src/emerge_options.rs:147` → `("--status", None)` in the
  option table (still current).

No other `emerge` output may move (plan Global Constraints); exact help
text pinned in S1.
