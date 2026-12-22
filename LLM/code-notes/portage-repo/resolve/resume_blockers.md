# crates/portage-repo/src/resolve/resume_blockers.rs
Blocker removals for `emerge --resume`, computed again from the tree and vdb as they are at resume time.

## fn resume_blocker_removals
- Backlog #1074. The resume list keeps merge rows only, like Portage's `Scheduler._save_resume_list`, and `depgraph._resume_depgraph` rebuilds the graph and with it the blocker uninstall tasks. The tree, an overlay or the config may change between the failed merge and the resume, so a saved removal could be stale (blocker gone: a needless removal; new blocker: a missed one). This pass is the recompute: it does not resolve again, it reads the loaded rows' dependency strings from the current metadata (the binary's baked ones for a binary row), applies their USE and runs the resolver's own blocker classifier over them plus the installed packages' blockers.
- Differences from Portage: the loaded rows carry no dependency edges, so "a walked node with parents" is judged by the world and system closure only (`required_set_reachable_cps`); a blocked package the required set still reaches is reported in `unresolved` and the resume refuses. A package that only a merge row needs is caught afterwards by portuale's `rows_broken_by_removals`, which refuses too, as Portage does for a blocked package with parents. The removal is ordered after the last merge row it follows (`place_removals` in portuale), also for a runtime `!!` blocker: Portage 3.0.84 treats only a build-time `!!` under `--buildpkgonly` differently (read in `depgraph.py`, not run).
- The rows' USE is the full effective set, so conditionals on `elibc_*` and other hidden flags are judged.

## fn removals_from_pending
- Removable orphans of the removals are added like the normal plan does (`removal_orphans`, `insert_orphan_removals`); a kept orphan makes the block unsolvable. With no world file nothing is protected and the orphan step is skipped, as in `settle_removal_orphans`.
- `causes` is the diagnostic half: why each removal is there, so `--resume` can compare it with the plan's record (`planned_removals` in the resume object). Nothing reads the record to decide a removal.
