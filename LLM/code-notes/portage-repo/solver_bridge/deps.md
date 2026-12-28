# crates/portage-repo/src/solver_bridge/deps.rs
Target slot choice, atom slot pinning, dep-tree arm filtering and bounded-deep reachability.

## fn target_slot
- Reads `SlotDep`'s `Display`: `0`, `0/1.2`, `0=`, `:=`, `:*`.

## fn without_self_alternatives
- #34 S5 G3: one dep class with direct self-cycle `||` alternatives removed, applied in `BridgeRepo::versions_for` on both the repo and installed-only arms (until #755 resolvo read `record.deps` straight from `LazyRepo`, so its output did not move). A `||` branch naming the candidate's own cp-slot (`names_own_slot`: unpinned, or a named pin equal to the candidate slot via the same reading as `target_slot`; bare `=`/`*` operators conservatively kept) is dropped unless an installed instance satisfies it (`installed_satisfies_self`: same cp, slot-compatible, version floor via `PortageVersionSet::from_operator` when the atom carries one; unparsable installed versions count as satisfying). Kept: self atoms outside `||`, `^^`/`??` groups, blockers, other-slot pins, and a group left with no alternative (original form). Recurses through `AllOf`/`UseConditional` (a `||` behind a USE gate filters too). Portage: `depgraph.py:778-793` (graph-added preference with the gwydion-dylan self-or-bin precedent), `dep_check` circular handling. No ported code (rule restated bridge-side), no comment. Cut note: an installed self satisfying the branch keeps old behaviour (the engine may then pick the rebuilding self and report the cycle — the G5-adjacent `||`-choice engine limitation, §0.4 territory, not this slice).
- Tests: `pg34_self_pubgrub_pv_picks_the_bootstrap_sibling` + `-pvuD` (`[selfboot, self]`, fail pre-fix with `[self]` only — the engine picks itself and the mapping reports the buildtime self-cycle) and `pg34_self_cycle_rule_keeps_non_choice_self_edges` (bare/`^^`/all-self/other-slot kept; installed-self kept).

## fn without_replaced_build_self_deps
- Backlog #1243: mirrors the walk's `parent_replaces_installed_child` for the pubgrub engine. A plain `DEPEND`/`BDEPEND` atom naming the candidate's own cp-slot while an installed same-slot instance satisfies its version range is dropped: the installed instance is present before the build and the candidate replaces it afterwards. `RDEPEND`/`PDEPEND` classes are untouched, so the engine still holds upgrades those shapes would break. Tests: pmtest `test_1243_*`.

## fn target_slots
- #34 S1: a bare target atom used to become a root target in every slot (`packages_for_cpn`). Portage selects the slot of the best visible match (`depgraph.py` `_select_pkg_highest_available`) and, only under `--update`, adds the installed slots (`_greedy_slots`, `depgraph.py:5385-5427`, `:5896-5930`) whose best match is lower than the overall best; it never adds non-installed sibling slots. `target_slots` computes that set from `LazyRepo::load_versions` (already visibility-filtered) and the atom's version restriction; an empty result falls back to the old fan-out, so an all-masked target keeps its error path.
- `_greedy_slots` also drops a slot when a blocker lookahead excludes it (`blocker_lookahead`): `greedy_blocker_lookahead` runs the default solver's `greedy_lookahead` over each slot's best loaded candidate (#433; the default solver ports both passes since #359 S3, `resolve/greedy_slots.rs`). Tie on the best version between slots picks the lower slot string (Portage picks the first in its own order).
- Trace: `pg-target <cp> slot=<s1,s2>` now lists the chosen slots, not `*`.

## fn deep_bounded_depths
- #432 (S-11(c), 2026-10-19): min dep depth per `cat/pkg` from the top atoms (depth 0) for `Deep::Bounded(n)` without `--emptytree`; `None` otherwise. Installed CPNs contribute their vdb deps (`installed_parsed_deps`) under the vdb USE (`installed_pkg_iuse_and_use`), repo-visible CPNs their repo deps (`load_versions`) under the config USE (`use_of`) — the two USE sources `desired_use` answers the engine with; DEPEND/BDEPEND ride only with `with_bdeps`, like the walk's installed-deps enqueue. Depths `<= n` are recorded (the downgrade `want_update` reach) but only depths `< n` are queued further (children would be past both the reach and the expansion bound). Approximations: choice-group branches all count (branch choice needs the solve, same over-approximation as the closure); a cp that is both installed and repo-visible contributes both readers' strings (an in-bound upgrade re-merges fresh). Blockers skipped, unparsable/missing CPNs dropped (`cp_exists`), top-level blockers not seeds — all mirroring `closure_seeds`.
- `KeptInstalled::of` derives both consumers from the one map: `deep_allowed` (installed cpvs with depth `< n`) and the downgrade reach (cps with depth `<= n`).

## fn refs_under_use
- #432 (S-11(c), 2026-10-19): referenced-CPN traversal of parsed dep entries under a USE set for `deep_bounded_depths`: `UseConditional` branches the flags switch off are pruned (the engine evaluates the same way), every choice-group branch is followed, blocker atoms are skipped. Unlike `referenced_cpns` (USE-unevaluated, both branches) it takes the flags, so e.g. an installed package built without `wantdep` does not pull its `wantdep? ( ... )` child into the bounded reach.

## fn without_unsatisfied_binary_build_deps
- Backlog #1244, #1245: the PubGrub engine treats every offered dependency as required. For a binary record, its build-time classes (DEPEND/BDEPEND) are optional like Portage's `optional=pkg.built`: each atom with no visible (`lazy.load_versions`) or installed candidate is dropped, as is any blocker in those classes, and a group left empty disappears. An existing build dependency stays offered and is pulled in; RDEPEND/PDEPEND/IDEPEND are untouched. Pinned by pmtest `test_1244_*`, `test_1245_*` and Rust `binary_build_time_deps_keep_only_satisfiable_atoms`.

## fn without_absent_alternatives

#730: the `portage-atom-pubgrub` crate drops a dependency on a package it does not know (`provider/mod.rs`, "remove dependencies on packages not present"); a `||` arm of such a package then has empty dependencies and counts as satisfied (`virtual/perl-Storable-3.410.0` has `|| ( =dev-lang/perl-5.44* ~perl-core/Storable-3.410.0 )` and there is no `perl-core/Storable`). The bridge removes those arms in `versions_for`, after `without_self_alternatives`. "Absent" means the cp is outside the closure (no repo directory) and not installed; an arm that exists but is masked stays, so autounmask still sees it. Pin: pmtest `test_727_a_kept_provider_picks_the_virtual_that_accepts_it`.
- Backlog numbers removed from the comment (original text): Drops the `||` arms no package can satisfy: an arm naming a cp with no ebuild in any repo (outside the closure) and no installed instance. The pubgrub crate drops a dependency on an unknown package, so such an arm would count as satisfied with empty dependencies (#730). A group with no satisfiable arm is kept whole, so the miss is still reported.

## fn without_absent_alternatives (#848)
- An arm is also absent when every version of its cp is invisible (masked, for example by the older-owner retry) and nothing installed satisfies it. Before, only a cp outside the closure counted: a fully masked arm stayed, the pubgrub crate dropped the dependency on a package with no versions as satisfied, and `p848top` was planned with neither arm (root `or848`, health: `RDEPEND not matched`). Reproduced without #844 by masking the first arm in `package.mask`. Mutation: restoring the closure-only test fails `test_848_*[or-second-arm-replaces-the-owner]`.

## fn root_target_slots: set members
Backlog #1203 (2026-12-24). The bridge expanded every unslotted request atom to the lower installed slots, set members included, so `-puD @world` upgraded `postgresql:17` and `pwsh-bin:7.6`, which no atom selects. Portage expands `AtomArg` only (`depgraph.py`, `select_files`), as `greedy_slot_atoms` of the default solver already did through `set_args`. Pins: `tests::pg34_gs_pubgrub_set_member_upgrades_no_lower_slot`, pmtest `test_1203_set_member_slots.py`.

## fn join_same_package_atoms / only_joint_slot
Backlog #1207 (2026-12-24). The engine solves each atom alone, so `>=gexiv2-0.14.0` beside `<gexiv2-0.15.0` got the new 0.16 slot for the first one. When every visible or installed version satisfying all the slotless atoms of one package in one group is in one slot, that slot is written into each of them. PMS lets two atoms be satisfied by two slots, so nothing is changed when no version satisfies all, or they span slots. Not joined: an atom in a group with one outside it, and members of `||`. Pin: pmtest `test_1207_two_atoms_one_slot.py`.

## fn parse_deps, fn without_provided
- The bridge ignored `package.provided`: `--solver=pubgrub` built a package the user had declared as provided, and its dependents pulled it in. Found while closing #1281. All dependency strings pass through `parse_deps`; requested atoms are taken out in `resolve_pubgrub` and reported in `pprovided_atoms`; `bridge_validate_aborts` skips them, else it would report a miss.
- A `flag?` group that is an alternative of `||` is kept whole when it is all provided: with the flag off it satisfies nothing.

## fn without_switched_off_arms
2026-12-28, found while testing opencode's review finding on `without_provided`: `|| ( on? ( b ) a )` with `on` off made pubgrub choose the first arm, which needs nothing, and the run then stopped with "there are no ebuilds to satisfy a". It runs after the `||` overrides, so the group numbers that `or_member_view` shares do not move. A provided atom inside a conditional arm leaves the arm with no children (`without_provided`): with the flag on, the arm needs nothing.

## fn without_provided
2026-12-28 (opencode review 005): an arm whose atoms are all provided stays as an empty conditional: with its flag on the group is met, with it off the arm is dropped by `without_switched_off_arms`.
