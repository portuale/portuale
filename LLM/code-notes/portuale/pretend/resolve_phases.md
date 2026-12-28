# crates/portuale/src/pretend/resolve_phases.rs
Running the resolver: the first pass, the locked merges, the complete-graph pass, and the running-root repaint.

## fn resolve_once
- #72 B2c: the blocker classification follows Portage's complete-mode retry even on a non-complete pass (`blocker_retry_seed_atoms`), while `complete_seed_atoms` stays gated on `with_seeds` -- filling *that* field here would switch the slot-operator-rebuild scan on for every plain resolve (the trap the plan calls out).
- New code builds a `ResolveRequest` and calls the runtime-selected `Resolver` directly (see `resolve_pretend_graph`'s doc comment) -- this is the one production call site that carries `--solver=`.

## fn run_resolve_phases
- Split (pure move) into `ResolvePhasesCtx`, `run_phase`, `handle_resolve_result`, `run_resolve_passes`, `phase1_locked_merges`, `phase2_complete_reuse` and `carry_phase1_missed`.
- Portage never prefixes a `!!!`-headed report (masked packages, the REQUIRED_USE "has unmet requirements" block) with `emerge: ` -- it is `writemsg`-emitted verbatim by `_show_unsatisfied_dep`.
- Phase 1 is **always non-complete** -- the authoritative merge list. Portage's `_complete_graph` runs *after* the normal graph is built and only extends it (graph-or-installed selection, never a new merge).
- The `cp`s phase 1 would actually merge -- Portage's "already in the graph" for `_select_pkg_from_graph`.
- Phase 2 (`_complete_graph`): run when `--complete-graph` is explicit, or auto-enabled -- Portage's `depgraph.py:8581-8648`, re-walk in complete mode when the first graph changes an already-installed package and `--complete-graph-if-new-use`/`-if-new-ver`/`--rebuild-if-new-slot` is on. Portage has no `--deep` condition (it forces deep itself when not already deep); when `--deep` already forced the deep walk, the locked-gate re-resolve is skipped -- the deep walk already visited the reachable closure -- and the phase-1 walk is instead re-run below with only the `complete_seed_atoms` fed in (they feed `slot_op_reachable` and nothing else -- see `ResolveCtx::new`).
- `--deep` in force (the only way to reach here with `auto_enable` true): Portage would still run `_complete_graph`, so the phase-1 walk is re-run with the seeds fed in.
- Backlog #242 Slice D: repaint running-rooted rows from the running root's own profile (S0 section 2) -- merge entries and abort-partial rows alike (the circular re-display renders the partial list). Single-root runs (and hermetic trees without a running profile) keep the resolve-time target paint.
- Backlog #351 S7: the resolve-error handler prints the resolution notice (stdout) before the report when `top_level_abort_notice_shown` fires — a non-`--pretend` top-level all-masked abort — via `show_resolution_header_with_counts(opts, 0, opts.backtrack_max)`. The notice precedes the stderr block as in Portage (resolution display runs before `display_problems` there).
- Backlog numbers removed from the comment (original text): The seeded walk is dropped when every update it withholds beyond the first walk's is held by an installed consumer's build-time dependency alone (#816): the first walk never meets such a pin, and a rebuild does not need it.

## fn run_resolve_phases (#394 restart + locked-merge reuse)
- Backlog #394: the restart itself lives in the driver's feedback loop (`step_rebuild_if_restart`, the #24 S3 precedent -- routing the rebuild through the `Backtracker` instead of synthesising an entry), not here: the budget, the `passes - 1` count and the `--backtrack=0` gate come for free, and every `resolve()` (phase 1 *and* phase 2) re-derives its own rebuilds. The report's sketch put the loop here; the driver home is smaller and keeps pubgrub untouched (the bridge never runs the driver).
- Phase 2 reuses phase-1 merges (`complete_reuse`, except restart reinstalls -- the complete walk re-derives those through its own scan + restart, which is also what records their `r`, exactly like the slot-operator rebuilds) so complete mode's no-update rule cannot demote them. The phase-1 restart count carries over only when phase 1 did a `--rebuild-if-*` restart (`rebuild_if_reinstalls` non-empty): an unseeded first walk can misfire a slot-operator probe the seeded re-walk avoids (r25: 1 vs 0), and Portage reports the re-walk's own count there.

## fn run_resolve_phases (#394 reuse excludes reinstalls)
- `complete_reuse` carries only `New`/`Upgrade`/`Downgrade` picks: every `Reinstall` re-derives through the complete walk's own machinery, so a reused record can neither freeze a dropped `r` (the `soc` top-level consumer) nor skip the eliminate latch that withholds the display pair. `--reinstall-atoms`/USE/argument reinstalls re-derive identically through their complete-safe flips.

## fn run_resolve_phases (complete_reuse, multi-slot)
Bed G-R (2026-10-20) found that reusing phase 1's picks keyed by cp lost one
slot of a multi-slot cp: `www-client/firefox`, thunderbird, nautilus and
gnome-shell dropped `dev-lang/rust-bin:1.96.1` next to `:1.94.1` (Total off by
one). Cps with more than one phase-1 entry are now removed from the reuse map
and re-resolve as before the #394 change. Verified on the bed: the four probes
are byte-identical to the pre-#394 baseline.

## fn colorize_abort_report
- Backlog #453 A: the resolver library builds abort reports plain, so Portage's `_show_unsatisfied_dep` spans (`BAD`/`INFORM` masked and REQUIRED_USE headers, `green` missed atom, `INFORM` chain nodes; `depgraph.py:6932-6936,6993-6999,7040-7043,7074`) are coloured at the print site in `run_resolve_phases::handle`, line by line. Disabled colour is the identity, so uncoloured pins are untouched.

## allow-list wiring (#571)
- The production `ResolveRequest` carries the run-shared `Categories` (`Some`); the abort path's `misspell_suggestion_block`, the complete-graph auto-enable gate and the running-root repaint gate on the same shared set, so the unlisted-category `!!!` fires once per run.

## fn run_resolve_phases required-use preamble (#519)
- A REQUIRED_USE unmet-requirements abort prints the resolution preamble first (stdout), like every other `--pretend` run that reaches resolution: Portage emits it at action start (`_start_resolution_display`), ahead of the rows.

## fn run_resolve_phases (slot conflict while backtracking, backlog #602)
- `auto_enable` is also true when the first walk's `GraphResult::slot_conflict_backtracking` is set: some pass held a slot conflict with `--backtrack` above 0. Portage's `_resolve_conflicts` (`depgraph.py:9473-9480`) sets `complete` in that case, whatever the `--complete-graph-if-new-*` / `--rebuild-if-new-slot` switches say (`_accept_blocker_conflicts` is always false while backtracking, `9302-9314`), so the world consumer is walked and its slot-operator rebuild is found.
- When the conflict is the only reason for the second walk (`conflict_only`), the result keeps the first walk's backtrack count (the larger of the two) and, when the second walk has none, its missed-update and missing-dependency reports. The second walk reuses the first walk's picks, so it never meets the conflict again; without the carry-over 8 pinned tests and 46 corpus rows lost their skip block or count (all-new graphs such as `bkt3d bkt3c`, `mgfa`, `r592atop`), where Portage's complete mode changes nothing visible. The `--debug` trace is switched off for that second walk, so the narration stays the first walk's (`slotconfgroup`).
- The per-pass `ResolveCtx::portage_complete` is not changed: the second walk already carries `complete`, and the captured rows match without it. Portage's uninstall-task trigger (`10399-10416`) is not modelled.
- Shape `w602*` (evidence `LLM/evidence/2026-11-06-sweep/602/`): with the switches off, `=w602prov-2 w602s w602a` now prints `r U w602prov-2` and `rR w602cons-1`. The backtrack count stays 1/20 against Portage's 3/20 (#670; the default-switch run already differed, 5/20 against 3/20).

## fn run_resolve_phases (complete walk seeded with the settled masks)
- The complete walk (`want_complete`) gets `ResolveRequest::seed_masks` = phase 1's `GraphResult::settled_masks`: the `runtime_pkg_mask` (and its insertion order) of the backtrack node phase 1 settled on, copied into `BacktrackParams::initial`. Portage's `_complete_graph` runs inside the depgraph that settled (`_resolve_conflicts`, `depgraph.py:9473-9480`), so a version that depgraph's backtracking masked stays masked there.
- Without it a top-level argument re-resolved from scratch: bed `l0-20261107T041916Z`, `virtual/perl-ExtUtils-MakeMaker`. Phase 1 masked `perl-5.44.0` and then `MakeMaker-7.780.0` and settled on `R 7.760.0`; the conflict-only complete walk (#602) re-picked `7.780.0`, and in complete-locked mode its unsatisfiable `|| ( =dev-lang/perl-5.44* ~perl-core/... )` was dropped without backtracking, so it printed `U 7.780.0`. An explicit `--complete-graph` did the same before #602. Hermetic: `virtual/p651th`, `virtual/p651enc` (`tests_p651.rs` `complete_walk_keeps_the_masks_the_first_walk_settled_under`, pmtest `test_602_complete_walk_keeps_the_settled_backtrack_masks`).
- The `--deep` auto-enable re-run (`run_resolve(false, &[], true, ...)`) is a full search of its own and is not seeded.

## progress counters (#977 S2)
- `RunResolvePhasesArgs`/`ResolveOnceArgs` carry `Option<Arc<ProgressCounters>>` and `resolve_once` forwards it into `ResolveRequest::progress`. The production call site passes `None` until the event timer slice wires the sink's counters; the resolver then takes the `Option` branch everywhere and nothing is written.
- The speculative duplicate of phase 1 gets `progress: None`: it runs beside phase 1 on the same graphs, so counting it would double `nodes`/`deps` and its search start would reset the shared `restarts` mid-run. The sequential seeded re-run (speculation off) carries the counters.
- After the complete pass and the `--rebuild-if-*` carry
  (`result.backtrack_restarts.max(phase1_restarts)`), the counters are
  re-stored from the final result and the phase becomes `Order`. This is the
  only place that sees the adjusted number the text line prints; without it
  the snapshot could hold a walk's own count while the line printed the max.

## fn note_solver_without_rebuild_if
- 2026-12-27: `PubGrubResolver` hands a `--rebuild-if-*` run to the default solver. That was silent; the user who asked for pubgrub is now told on standard error.
