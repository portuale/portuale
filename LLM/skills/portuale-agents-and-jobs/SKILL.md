---
name: portuale-agents-and-jobs
description: Use when delegating portuale work to a subagent or an opencode worker, launching a long background job, waiting for one, or deciding whether a worker is stuck, finished or still writing files. Covers which agent and model to pick, launch spacing, liveness checks, completion notices, and the rules for scripts that are running.
---

# Delegating and watching long work

Rule of the repo: the coordinator plans, reviews and commits; workers execute.
Reviewing code and tests that an agent wrote is never delegated.

## Which agent, which model

- **Claude subagents cost the owner's 5-hour budget.** Default model for a
  subagent is `sonnet` (`CLAUDE_CODE_SUBAGENT_MODEL`); pass `model: "haiku"`
  for mechanical work. Treat Sonnet as the ceiling and ask before using Opus
  (the 2026-11-11 owner decision; `plan-reviewer` and `portage-oracle` are
  declared `opus`, so launch them with `model: sonnet` unless told otherwise).
- **Prefer the typed agents** that pin a model: `verify-pass`, `bed-runner`,
  `closeout-scribe`, `fixture-smith`, `probe-capture`. A bare `general-purpose`
  launch has no model of its own and inherits the expensive one (it once
  reached 61% of the usage).
- **opencode workers** (`opencode run --agent <name>`, definitions in
  `~/.config/opencode/agents/`) are the cheaper execution path:
  `muse-spark` (implement), `muse-spark-ro` (read-only research), and the
  `muse-probe-capture`, `muse-fixture-smith`, `muse-bed-runner`,
  `muse-verify-pass`, `muse-closeout-scribe` clones. List the directory before
  assuming an agent exists.
- When a kind of job is new, run a side-by-side trial instead of assuming which
  path is better.
- One writer per crate or file set. Tell every worker in its brief: "do the
  work yourself, do not start sub-agents or tasks".

## Launching an opencode worker

```
sh LLM/tools/scope/oc.sh <slug> <agent> <workdir> <brief> <log>
```

Run it with `run_in_background` and `timeout: 7200000`; the default background
limit of 30 minutes kills long slices. Keep briefs and logs under `/tmp`
only briefly (it is volatile); anything worth keeping goes in the gitignored
`.superpowers/sdd/<batch>/`.

- **Stagger parallel launches by at least 60 s.** Launches that start close to
  each other hang silently (empty log, ~0 CPU).
- **A single launch can hang too.** Within 3 minutes check that the log is
  non-empty and that `opencode session list` shows a new session. If not,
  `ocstop.sh <slug>` and relaunch. A loop that only waits for the worker to
  exit cannot see this.
- Name the mirror and the work-space rule in every brief that fetches or writes
  a lot (`portuale-host-environment`).

## Watching, and knowing it is done

- Never sleep a fixed time and then look. Arm `ocmon.sh <slug> <log>` at
  launch, in the background, and report its verdict and tail when it exits: it
  polls every few seconds and returns on the first `DONE` (0), `FAILED` (1),
  `STALE` (2), `STOPPED` (4), `TIMEOUT` (5) or `NO-SCOPE` (6). A launcher
  exiting is not completion.
- `ocmon.sh` only reads. `STALE` means "nothing moved for `--stale` seconds"
  (default 60, and 240 before the first line), not a kill: decide with
  `ocstatus.sh` and stop with `ocstop.sh` if it is really stuck. It reads the
  terminal line only, so a worker's red-phase `FAILED ...`/`panicked at` lines
  do not trip it; the brief's final `DONE`/`DONE_WITH_CONCERNS`/`BLOCKED`
  status does, and `STOPPED`/`STALE` print the tail. For a job outside a scope
  (a plain `shell` background command) pass `--no-scope`; the harness's own
  completion notice already covers those.
- For a job that has no notification, use `ScheduleWakeup` or a timer, and check
  liveness at least every 45 minutes: transcript mtime, `ocstatus.sh`,
  `opencode session list`, and the files the worker should be writing. Nothing
  moved for ~45 minutes means stuck: stop it through its scope and relaunch or
  report.
- `ocstop.sh` ends only the `opencode run` client. The worker's session lives in
  the shared `opencode serve` process and may keep editing for minutes. After
  any stop, check `opencode session list` (a stopped worker whose last-update
  time keeps moving is alive) before relaunching on the same files, and wait
  until the files stop changing. Two writers on one tree overwrite each other.
- Never use `ps`, `pgrep -f` or `pkill -f` to decide or to kill: a pattern
  matches its own command line and bystanders. Scopes only
  (`LLM/tools/scope/README.md`).

## Scripts that are running

Never edit a `.sh` file while a run is executing it: bash reads scripts
incrementally, so an edit moves the offsets and the process runs garbage (a
40-minute L0 run once ended in a syntax error before the final comparison).
Check `ocgrep.sh` first; wait for the run, or work on another file. If it
already happened, the per-atom logs in the run directory are still valid:
re-run only the lost final step by hand (for L0:
`compare/resolve-compare.py` and `check-invariants.py` on the run directory).

Do not rebuild `target/release` while a bed runs from it either
(`portuale-tests-harness`).
