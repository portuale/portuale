# crates/portage-repo/src/resolve/cycle_break.rs
`--cycle-break`: a transient reduced-USE build that breaks a circular dependency (Portage 3.0.84).

## module
- Grounding: Portage 3.0.84 commits `238ae9ad8` (transient Package identity / config setcpv / tracker / world / binpkg), `48783ebf5` (`--cycle-break=y`, scheduling and graph rewrite), `d931a403b` (pending-rebuild warning), `c0b0b6696` (circular report hint / JSON `cycle_break`), `e976d5c2e` (autounmask note/hint). References: `_emerge/depgraph.py` `_schedule_cycle_break`, `_cycle_break_find`, `_cycle_break_longer_handlers`, `_cycle_break_path`, `_cycle_break_child`, `_apply_cycle_break`; `resolver/circular_dependency.py` `cycle_break_solutions` / `_descendants`; `_emerge/resolver/output.py` temporary-build marker; `_emerge/Scheduler.py` `_pending_rebuilds` / resume `cycle_break`.
- `GraphEntry::cycle_use_changes` is the transient identity (`Package.cycle_use_changes` in Portage) and `GraphEntry::cycle_targets` carries the redirected edges, since the Rust graph is a flat entry list. Transients are added in scheduling insertion order (`CycleBreakSchedule`), matching Portage's dict order for the iterative edge redirect.
- The rewrite keeps the charter 2a bootstrap separate: a plain resolve still bootstraps a single-flag cycle; `--cycle-break=y` uses this module's transient rewrite, and an explicit `--cycle-break=n` leaves the bootstrap off so the circular report and its hint are visible.
- Limits: `MAX_CYCLE_BREAKS = 10`, `MAX_CYCLE_BREAK_DEPTH = 5` (Portage `_max_cycle_breaks`, `_max_cycle_break_depth`); the refusal line is printed once per run through `ResolveCtx::cycle_break_limit_shown`.
- `cycle_break_hint` is the exact two-line `Alternatively, emerge --cycle-break=y might build ...` message shared by the circular report and the autounmask note. The flags are sorted as rendered tokens (`-a` before `b`), as Portage sorts them.

## fn cycle_break_candidates
- `cycle_break_adds_deps` is asked for every candidate (#1191), not only when the solution enables a flag as Portage's `_cycle_break_candidates` does (quirk Q40). Turning a flag off can add a dependency (`!flag? ( dep )`) or a USE dependency (`dep[flag=]`, `dep[!flag?]`), and `apply_cycle_break` only drops edges, so the temporary build would miss it. A rejected candidate falls back to another candidate, the autounmask USE change, or the circular report.
- Nothing pulls the new dependency into the graph. A candidate is also rejected when the added atom happens to be installed already.

## fn cycle_break_adds_deps
- An atom is not added when the current USE already requires the same atom with at least the same USE dependencies (`atom_requires`). A plain string comparison, as Portage's `_adds_deps` uses, would call `dep` new when the current USE asks for `dep[flag]` (from `dep[flag?]`), and refuse a valid break once it is asked for turned-off flags too.

## fn cycle_break_adds_deps
- #1226: a dependency only the temporary build has is accepted when it is installed in every root involved, or when the complete build already depends on the same package and the plan's instance satisfies it (`dev-libs/c[!x?]`). Portage 3.0.84 accepts any, also a missing one, which its plan then lacks; portuale still refuses that.
