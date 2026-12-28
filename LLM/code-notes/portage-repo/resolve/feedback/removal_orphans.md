# crates/portage-repo/src/resolve/feedback/removal_orphans.rs
Installed packages that a plan's blocker removals leave unmet (backlog #844).

## module
- Owner rule 2026-11-29 (A), charter property 1: the end state of a plan is consistent. When a blocker unmerges package P and an installed consumer C still needs P, the plan asks the repo's own depclean closure (`depclean_cleanlist`, the call `emerge --depclean` makes; roots are the world atoms, `@system`, `@profile`) whether C is kept. Removable: the plan unmerges C too, before the row of what it needs (`insert_orphan_removals`). Kept: the plan is refused (`orphans_refusal`), after trying the blocker owner's older versions (`older_owner_request`).
- Replaces the earlier prototype described in `co_upgrade.md` (`fn pin_hold_request (#838)`), which only refused. Evidence: `LLM/evidence/02.844/` (`STOP-1.md`, `before/`, `prototype-patch/`). Portage unmerges P only and leaves C unmet (captures `oracle_b4_*`); portuale differs on purpose.
- Both solvers call the same code: the default solver in `driver.rs` (`settle_removal_orphans`), pubgrub in `solver_bridge.rs` (`settle_removal_orphans` after the solve rounds, so a round that fails later cannot skip it).

## fn removal_orphans
- Entry point over a plan: the removals are its `Uninstall` rows. Delegates to `orphans_of_removals`.

## fn orphans_of_removals
- Follows the chain: a removed consumer may orphan its own consumers, so removable orphans join the removal list. A package the plan merges is judged by the walk; one it only keeps (an `AlreadyInstalled` row) is judged by what is left of its providers (a first version used "any non-Uninstall row" and missed the world consumer of root `blkw`).
- The installed list is sorted by cpv: the vdb is read in directory order and the plan must not depend on it (`test_output_is_identical_under_shuffled_directory_order` was red without it).
- A `:slot/sub=` binding counts without its sub-slot (`met`): a rebuild mends a stale binding, a missing package nothing mends.
- Roots: `blk`, `b44` (removable), `blkw`, `b44w` (kept, world), `blkb`, `b44b` (kept through a build-time edge of `p844bd-1`); `LLM/evidence/02.844/mkroots.sh`.

## fn depclean_kept
- When a dependency string cannot be read the closure is unknown: every installed package counts as kept (refuse rather than remove).
- Answers the same question `emerge --depclean` answers on the same root: `repos`, `dynamic_deps` and `ignore_built_slot_operator_deps` are threaded from the callers (`RemovalOrphansArgs` / `PlanRemovals`, filled by `orphans_of_removals` / `orphans_core`) instead of the old vdb snapshot (`Raw`), so the keeps-check reads installed `*DEPEND` through the live overlay (`Effective`) `depclean_cleanlist` walks. Portage's `FakeVartree._apply_dynamic_deps` applies to every `_calc_depclean`, including the one behind this keeps-check, so a no-revbump `RDEPEND` addition is visible here too.
- Sources: the default solver passes its `ResolveCtx` fields (`repos`, `dynamic_deps`, `ignore_built_slot_operator_deps`); pubgrub passes the request flags and re-discovers `repos` with the same `find_repos(&req.config_root)` call the solve rounds feed `LazyRepo` (equivalent to threading `&lazy.repos` out, without churning the rounds' return type). The fast plan (`portage-world/src/blockers.rs`) passes its own `repos` and the dispatch default (overlay on, built slot-op off): no `--dynamic-deps` flag reaches that crate. Pinned by `depclean_kept_sees_a_no_revbump_rdepend_addition` (unit) and pmtest `test_plan_keeps_a_provider_depclean_keeps_via_a_live_rdepend` (the blocker shape).
- The consumer side stays on the recorded read: `orphans_core` judges what a consumer needs from the vdb file (`recorded_runtime`, `Raw`), while the keeps half uses the live view. Owner decision 2026-12-03: the asymmetry is deliberate, not a residue. The vdb records what was actually built, so a no-revbump *dropped* dependency may still be linked by the installed binary and removing its provider can break the consumer; the health checker judges charter property 1 from the vdb record of every package that stays (`../pmtest/pytests-contract-suite/health_checker.py`, `read_vdb`), so a live-view consumer half would produce plans it reports as broken; and the live view would also run the other way: a no-revbump *added* dependency makes a new orphan, unmerged in cascade (`removal_orphans.rs:221-222`) or refused. The keeps half stays on the live view (#950) because there the overlay only adds keeps, the safe direction.
- Pin moved: `p844_a_kept_consumer_with_no_older_owner_is_refused_naming_the_action` (`tests_p844.rs`), second shape (`p844bd` in world). Recorded `p844bd-1` carries `DEPEND=dev-libs/p573virt` but its live ebuild (fixture DESCRIPTION: "no dependencies in the tree") carries none, so the overlay drops `p573virt-1` from the closure and the orphan is removable-side: `blocked_orphans` is empty. Charter property 1: `emerge --depclean` on the same root lists `p573virt-1` for removal (verified with the built binary before and after), so the plan must not refuse over it. Same class as the `--prune` pin blessed in the depclean fix (synthetic recorded-vs-live drift).

## fn blocked_orphans (was blocked_orphan_hints)
- #852: returns the kept consumers' cpvs and prints nothing; the block rows refuse the plan already. The unresolved-block case: the blocker closure already vetoed the uninstall (the plan prints `[blocks B]`, rc 1), so there is no `Uninstall` row. The unsolvable conflicts' installed targets are treated as the removals, and each kept orphan's cpv is stored in `GraphResult::blocked_orphans`.

## fn orphans_refusal
- Every kept orphan as one `Error::Detail` / pubgrub `Err` text (#852): `blocker_refusal` groups them by blocker owner and provider, so a provider is named once, each consumer is listed, and there is one action line. Before, only the first kept orphan was named.

## fn insert_orphan_removals
- Rows are inserted just before the row that removes what the consumer needs, in discovery order, so a chain unmerges consumer-first. `uninstall_entry` builds the row with the owners' `required_by`.

## fn older_owner_request
- Owner decision 2026-11-29: before refusing, try the blocker owner's next older version. The request is cloned with `=cat/pkg-ver` of each unsolvable owner added to `config.package_mask`; the visibility digest `is_visible_base` is frozen at config resolve time, so it is recomputed (without it the mask is silently ignored by the memoised `is_visible`). Masks already present are not added again, which ends the recursion (a missing guard overflowed the stack on `blkw`).
- Only when `blocked_orphans` is non-empty, so no other blocker plan changes.

## fn older_owner_plan_ok
- The plan with the owners masked replaces the refused one only when it has no kept orphan, no unresolved blocker, and still merges every package the refused plan merged (a dropped world package is not an answer).

## struct PlanRemovals, fn plan_removal_orphans, fn orphans_core (#845)
- The orphan chain no longer needs resolver rows: `plan_removal_orphans` takes the plan as facts (the merged `cat/pkg-ver:slot/sub` list, the `(category, package)` set the walk resolved, the removals with their owners) so `mrg --plan-world` (`portage-world/src/blockers.rs`) asks the same question as the two solvers. `orphans_of_removals` derives the facts from `GraphEntry` rows and calls `orphans_core`; behaviour of the solvers is unchanged (the whole suite is the proof). `Orphan` and `RemovalOrphans` became `pub` for that.
- `orphans_core`'s consumer half reads the vdb on purpose, not as a residue: see `## fn depclean_kept`.

## fn removal_order (#845)
- The unmerge order the fast plan prints: each removable orphan just before the removal of what it needs. Same rule as `insert_orphan_removals`, over plain `InstalledPackage` values instead of resolver rows. Test `removal_order_puts_a_consumer_before_its_provider` (mutation: inserting after the provider fails it).

## fn blocker_refusal (#847)
- Owner rule 2026-11-29, charter property 5: one form for every refusal that leaves a consumer unmet. The blocker text is `refusal_text` (the frame `hold_message` uses: what cannot be installed, the consumer, the provider and why, then "Unmerge <consumer> to allow the move, or drop <cat/pkg> from the request"). Before: `Cannot install B: it blocks P, which the installed C needs ... Run: emerge --unmerge cat/pkg`; the pins that moved are the `test_844_*` stderr pins and `p844_a_kept_consumer_with_no_older_owner_is_refused_naming_the_action`. Used by `kept_message` (both solvers) and by the fast plan.

## fn older_owner_plan_ok (#848)
- A blocker owner that nobody named (it came through a `||` arm or a dependency, not through `req.atoms` or the world seeds) may be absent from the older plan: another arm or version took its place. Before, every package the refused plan merged had to be merged again, so a `||` whose first arm owns the blocker was refused although the second arm was fine (root `or848`, fixtures `p848*`, `LLM/evidence/02.845/`). A named owner must still be merged (a dropped world package is not an answer).

## fn blocker_refusal (#852)
- Takes `(blocker, consumer, provider)` triples and returns one text per `(blocker, provider)` pair, consumers listed (several: one per line under "these installed packages", "Unmerge all of them"; one: the old wording byte for byte). Used by `orphans_refusal` (both solvers) and by the fast plan (`blockers.rs`), so the three paths say the same thing. Pins moved: `the_blocker_refusal_has_the_form_of_the_hold_message` (signature), pmtest `test_844_a_kept_consumer_with_no_older_owner_is_refused_naming_the_action` (the solvers print no extra message), new `test_852_*`. Evidence `LLM/evidence/02.851/` (root `m852`, bed probe `sys-apps/systemd-utils`: no `Cannot install` lines on either solver).

## fn alternative_owner_request, alternative_owner_plan_ok, removal_owners, masking_request, named_in (#851)
- Owner decision 2026-11-29 (A), charter property 3 (no needless work): in an `||` group, an arm whose choice forces uninstall rows (the blocker rule above) loses against an arm that forces none, even if it comes later. `removal_owners` records the owners behind the removable orphans; `alternative_owner_request` masks them (never one the request names) and `alternative_owner_plan_ok` accepts the new plan only when it has no `removal_owners` itself, is `older_owner_plan_ok`, and merges none of the masked owners (so a plain-dependency owner keeps its newest version and its consumers are unmerged, root `dpr848`; `or848` is unchanged: it is the kept-consumer older-owner path). `masking_request` is the mask-and-refreeze part of `older_owner_request`, now shared. The fast plan does the same in `avoidable_owner` (`portage-world/src/blockers.rs`), the same decision over `World` instead of `GraphResult`. Roots `or848r` (`p848alt`, no uninstall on default, pubgrub and fast), `dpr848` unchanged. Pin moved: pmtest `test_848_*` param `or848r`. Unit tests `p851_an_or_arm_that_unmerges_nothing_wins_over_one_that_does`, `an_or_arm_that_unmerges_nothing_wins_over_one_that_does`.

## fn installed_blockers, kept_by_depclean (#850)
- `installed_blockers`: the `!` atoms an installed package records in `RDEPEND`/`PDEPEND`/`IDEPEND` with its recorded USE applied (Portage `_validate_blockers` reads `Package._runtime_keys` for installed packages and ignores their `DEPEND` blockers). `kept_by_depclean`: which of the given installed packages the depclean closure keeps. Both are for the fast plan (`blockers.rs`).

## fn held_rows, older_owner_request, older_owner_plan_ok (#855, #856)
- Owner rule 2026-11-29, charter property 1 and 3: all three planners take the older non-blocking version when a blocker involves an installed package a depclean keeps, and refuse only when none exists. An unresolved block already means the closure keeps the package. `older_owner_request` used to fire only for a kept consumer (`blocked_orphans`); it now fires on any unresolved block against an installed package (a block between two planned rows has no older version to try; the owner version is masked as before) and also masks the planned rows an installed holder blocks (`held_rows`: unsolvable blocker, owner not merge-bound, matched version is a planned row; root `i850`). A refusal that finds nothing older stays what it was (roots `h855`, `k856n`).
- `older_owner_plan_ok` accepts a masked row whose package stays installed ("older version" is the installed one; before, a named owner had to be merged again, which refused root `k856`). An owner that is not installed and has no older version still fails the check, so the refusal stands.
- Tests `p854_*`, `p855_*`, `p856_*` in `tests_p844.rs` (mutations: no held-row masks fails `p854`; no installed exemption fails `p854` and `p856`).
- A package that blocks another slot of itself is left out of both rules (`held_rows`, the trigger, and the installed exemption in `older_owner_plan_ok`): the pinned slot-atom cases `test_oracle_289_*` and `test_oracle_296_*` keep their refusal (rc 1, `[blocks B]`), which a retry would have turned into "no update, rc 0".

## fn orphans_of_removals, fn depclean_kept (#1069)
- The keeps-check reads the end state of the plan, not the installed set as it is now: `replaced` (installed versions an `Upgrade`/`Downgrade` row replaces) keep nothing through their dependencies, and `needed` (`AlreadyInstalled` rows) are extra roots, both passed to `depclean_cleanlist_after` as `DepcleanPlanEnd`. Before, the installed `plasma-meta-6.7.5` kept `kwin-x11` although the plan replaces it with 6.8.4, which does not need it, and the plan was refused. The fast plan (`blockers.rs`) passes empty sets: it has no rows. Portage leaves such a consumer installed with its dependency missing; we do not (charter property 1). A later return to Portage's plan only needs these two sets emptied.

## fn alternative_owner_plan_ok (#1069)
- `owner_withheld`: a plan that holds back an owner's upgrade (an `Upgrade`/`Downgrade` row of the first plan) to spare an orphan is not the smaller plan: charter property 3 prefers the newer package. Without it the retry masked `qtbase-6.12.1` and kept the old one.

## fn older_owner_plan_ok
- #1252: a second attempt that failed (`result_failed`) never replaces the refused plan. Before, an aborted one did when the missing package was the blocker owner, and the report named the mask portuale had set itself.

## fn kept_at_end (#1472)
2026-12-28: the one definition of "needed" for both solvers (`BrokenPackages`, `drop_abandoned_pins`, `holder_fix`, `tree_refusal_fix`). It is the depclean walk `orphans_of_removals` already used (`plan_end` + `depclean_kept`), seeded with the sets, the requested atoms and `merge_bound_dep_atoms`; uninstalled rows keep nothing either. An unreadable dependency string makes every package count as kept.

## fn kept_at_end_of (#1473)
- The facts form of `kept_at_end`, for a plan that is not a list of graph rows (`portage-world`). It replaces `kept_by_depclean`, which judged the installed state without the plan's end.
