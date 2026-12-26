# crates/portuale/src/emerge_build/uninstall.rs
The `[uninstall]` rows of a merge plan, executed (backlog #1073).

## fn run_uninstall_entry
- Backlog #1073: until then every executor skipped `PretendOutcome::Uninstall` (the #72 B3 "execution is a non-goal" decision, `LLM/02.072-uninstall_merge_rows.md` section 7). A host `@world` update printed three `[uninstall]` rows, merged 934/934 with rc 0 and left `dev-qt/qtsensors` installed beside the `qtbase` that blocks it (charter property 1). The charter overrides the old non-goal.
- Ports Portage's `_emerge/PackageUninstall.py` `_start` / `_start_unmerge` in the parts that change the system: a missing VDB entry returns OK ("Apparently the package got uninstalled already"), `>>> Unmerging <cpv>...`, then the unmerge (`dblink.unmerge` through `MergeProcess`), here `ebuild_merge::unmerge_one_installed` with `is_replacement: false`, as `emerge -C` calls it.
- Left out, on purpose: the `_unmerge_display` selection block Portage prints before the line (with `clean_delay=0`), the `emerge.log` lines, `FEATURES=unmerge-backup` (`backup: None`), and the world update. Portage's `Scheduler._world_atom` removes an uninstalled package from world only when a command-line argument matches it; the resolver files `[uninstall]` rows for soft-blocked packages and removable orphans, which are not arguments in the cases seen so far.
- The log file is the package's own `build_log_path`, as `run_parallel_unmerge` sets it; the prerm/postrm elog goes through `elog::process_batch` like `unmerge_replaced_same_slot`, reading `${T}` from the unmerge builddir `<PORTAGE_TMPDIR>/portage/._unmerge_/<cat>/<pf>/temp` (backlog #1360).

## fn uninstall_waits_on_gone
- An `Uninstall` row's `required_by` holds its ordering anchors: the blocker owner (`resolve/blockers.rs`, `uninstall_entry`) or, for a removable orphan, the packages whose replacement makes it an orphan (`insert_orphan_removals`). If one of them failed or was dropped under `--keep-going`, its old version stays and may still need the package, so the removal is skipped. Portage's uninstall task is a graph node after the blocker owner; a failed owner drops it with the rest of the resume list.

## fn blocker_left_standing
- #1176: `--keep-going` dropped only the dependents of a failed package, so the owner of a blocker merged beside the package the failed one was to replace (or whose removal was then skipped). Portage recomputes the resume list and refuses the unsatisfied blocker; portuale drops the owner (and its dependents) and merges the rest. Used by the serial and mixed loop, the `-jN` scheduler and the remote plan. A blocker owner ordered before the failing package has already merged and stays.
