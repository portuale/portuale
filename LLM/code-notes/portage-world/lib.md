# crates/portage-world/src/lib.rs
First-pass walk of `@world`: per-slot best ebuilds, dependency atoms, and
the slot sets the reorder pass ranks.

## fn narrow_slotless (#739, #742)
- A slotless atom is one requirement, not one per slot. In check mode
  (`Options::rebuilds == false`: `mrg --check-world`) the atom is met by the
  visible slots already installed, else by the best slot alone; an installed
  slot satisfies the atom, so the check stays silent about newer slots.
- In plan modes (`rebuilds == true`: `mrg --plan-world`, including
  `=emptytree`) the same atom reaches the best visible slot only (the order
  of `rank`: visible first, then highest version, then repo priority), even
  when an older slot is installed. An older installed slot is listed only
  when another atom reaches it (an atom naming that slot, or a dependency).
  Grounded in charter property 3 (newest visible version every constraint
  allows): on this host the resolver's `-pvuDN @world` plan adds
  `app-emulation/wine-staging:11.21` as new while `:11.20` is installed, and
  the fast plan missed it before this rule; with the rule the cross-check
  `world-crosscheck.py` resolver-only row is gone and `--check-world` output
  is byte-identical.
- The same narrowing answers #742 (`mrg --plan-world=emptytree` listed both
  installed slots of `dev-libs/dualslotpkg`, the resolver's `-pe @world`
  only `:2`): one rule for what an atom without a slot asks for, in the plan
  and in `-e`. Which slots an atom reaches is mode-dependent, so `World` has
  no per-mode record of it; `World::reached` holds the first pass's slots.
- `Memos::newest_slot` carries the mode (set from `Options::rebuilds` in
  `walk`); `narrow_slotless` itself stays one branch: in plan mode the
  installed set is ignored and the existing keep-the-top fallback does the
  work. A bare atom whose slots are all uninstalled still lists exactly the
  best slot (`nothing_installed_takes_the_best_slot_only` covers both modes).
- Judged divergence (not a defect): dep-reached slotless atoms now also
  sprout their newest slot, which the resolver does not always do (measured
  on this host: `dev-lang/rust-bin:1.99.0` and `media-libs/gexiv2:0.16` are
  fast-only after the change). Direct probes (`emerge -pv =rust-bin-1.99.0`,
  `=gexiv2-0.16.2-r1`) merge both cleanly, so no constraint is broken and
  property 3 supports listing them; the plan output contract already discloses
  that the fast plan can list more than the resolver. The owner confirmed the
  rule (plan 06.739 Q1).

## fn branch_preference (#740, residue of plan 02.692)
- Doc-comment truth (checked 2026-11-28): "installed" means the *package* `cat/pkg` has any installed instance (`branch_preference_uncached` tests `self.installed.contains("cat/pkg")`), not an instance in the atom's slot or matching its version. Callers: the planner and `rebuild::reduced_recorded_atoms` (recorded `||` groups reduced against the installed `USE`). `AltPreference::BestVisibleInstalled` carries the same meaning.
- Portage's terms (`dep_check.py`, `dep_zapdeps` choice bins): a branch whose
  `cat/pkg`s are all installed (`Installed`) beats one that is merely
  available (`Available`); a branch with an atom no visible ebuild satisfies
  is `Unsatisfiable` and never chosen. Check mode keeps exactly this order.
- Plan-mode extension, portuale's own (charter property 3, not Portage): a
  branch every non-blocker atom of which the best visible candidate of its
  slot matches outranks a merely installed one. No slot named: the atom must
  match the package's best visible; a slot named: the best visible in that
  main slot, never a parallel slot (`w740prov:1` is best-visible with
  `w740prov-2:2` present). Order, best last: `Unsatisfiable` < `Available` <
  `Installed` < `BestVisibleAvailable` < `BestVisibleInstalled` (derived `Ord`;
  the two new variants are declared after `Installed`). The installed bit is
  the tie-break (selenium `|| ( firefox firefox-bin )`: both best-visible,
  `firefox-bin` installed, wins); an installed arm that is not best-visible
  (host `openssl:0/3`, slot 0's best is 4.1.0 sub-slot `0/4`) loses to a
  best-visible uninstalled one (`openssl-compat:3`).
- Gated on `Memos::newest_slot` (set from `Options::rebuilds`, the same flag
  as `narrow_slotless`); memoised per branch string (`Memo<AltPreference>`)
  because the rank scans every atom's candidates. Determinism: `rank` plus the
  listed branch order, `tie_break` unchanged.
- The arm alone is not the whole mechanism: taking arm 2 adds the requester
  `dev-libs/openssl:0/3`, and only then does the reorder pass (`chosen()` is
  the first visible version satisfying every requester) keep 3.6.5 although
  kept `app-admin/sudo`'s `openssl:=` best is 4.1.0. S0 capture
  (`LLM/evidence/02.740/requesters.stderr`): arm `[openssl-compat:3]` ->
  `Available`, arm `[openssl:0/3]` -> `Installed`; `dev-libs/openssl:0`
  `chosen=3.6.5` with `openssl:0/3` requested by exactly the four
  `openssl-compat` consumers and `openssl:=` by sudo et al.
- Pinning tests: `a_plan_prefers_the_branch_that_admits_the_best_version`,
  `the_same_branch_choice_in_check_mode_keeps_the_installed_one`,
  `a_best_visible_tie_prefers_the_installed_branch`,
  `a_stale_installed_arm_loses_to_a_best_visible_uninstalled_one`,
  `a_parallel_slot_arm_is_judged_against_its_own_slot`; end to end
  `portuale::plan_world::the_fast_plan_takes_the_newest_arm_of_a_disjunctive_dependency`
  and pmtest `test_740_the_plan_takes_the_newest_arm`.
- Per-slot installed test (#787, owner Q1 (C), 2026-11-28): an atom that names a slot counts as installed only when that main slot has an installed instance (`Memos::installed_slots`); a slotless atom keeps the per-package test. So `|| ( python:3.15 python:3.14 )` with only 3.14 installed ranks `:3.14` `BestVisibleInstalled` over `:3.15` `BestVisibleAvailable` and the fast plan pulls no new slot. Plan and check mode both use it; `rebuild::reduced_recorded_atoms` shares it. The resolver and Portage (`dep_check.py:738-810`, higher-slot arm kept under `--update`) still pull the new slot (#820); a new slot on request is #830. The newest version of the installed slot is still chosen (`chosen()`), pinned by `a_tied_or_group_still_upgrades_the_installed_slot` and pmtest `test_787_the_installed_slot_still_gets_its_newest_visible_version`. Pinning tests: `a_tied_or_group_keeps_the_installed_slot`, pmtest `test_787_a_tied_or_group_keeps_the_installed_slot`. Evidence `LLM/evidence/02.787/`.

## field World.use_guards
- Backlog #753: `(slot, slot it depends on)` -> the USE flags guarding that
  edge, parsed from the raw `*DEPEND` strings for every reached slot (the
  S0 seam: `repo_aux_metadata` + evaluated edge existence). No
  `effective_use_flags` call is needed — whether an arm is active is already
  encoded in the edge's existence (the walk evaluated it), so the guard
  relation is purely syntactic. Built in `walk()` next to `edge_kinds`.

## fn edge_use_guards
- Per-occurrence universal quantification over `conditional_guards`:
  every raw arm naming the dep's cp must sit under the flag, and at least
  one such arm must exist (vacuous truth would guard everything). Blockers
  never name an edge (they pull no merge). A `[flag?]` USE-conditional atom
  counts as unguarded here too (same conservative direction as the
  resolver side).

## fn analyse (guards, #760)
- The USE guard of a build-time edge (`node -> dep`: the flags whose removal drops every build-time arm naming the dependency's `cp`) is no longer a `World` field read for every edge. `bootstrap::select` computes it only for the edges between members of one reported cycle (`bootstrap.rs`), from the raw `*DEPEND` strings via `repo_aux_metadata` (the S0-proved seam, `LLM/evidence/02.753/`); `World::planned_use` is where the boot slot's declared USE comes from. Consequence: the guard of an edge outside every cycle no longer cuts the placement or closure walks (the resolver's `graph_view_reaches` never used it either).

## fn a_plan_prefers_the_branch_that_admits_the_best_version

- Charter property 3 (plan 02.740): in plan mode the `||` branch every
  atom of which the best visible candidate of its slot matches wins over
  the installed-matching branch, so the plan takes the compat arm and
  upgrades the provider instead of pinning the installed sub-slot.

## fn newest_arm_tree

- The openssl shape of plan 02.740: `w740user` reaches
  `|| ( dev-libs/w740compat:3 dev-libs/w740prov:0/3 )` and the kept
  `w740sudo` (like the host's profile `@system` sudo) reaches
  `dev-libs/w740prov:=`; `w740prov-3` (`0/3`) is installed while
  `w740prov-4` (`0/4`) and `w740compat-3` are visible.

## fn a_runtime_dependency_of_a_runtime_dependency_is_not_build_time

- Charter property 2 (backlog #746): a runtime edge out of a package
  nothing builds with is not a build-time need in fact, so the cut can
  still serialize the cycle there.

## fn a_build_tool_makes_its_runtime_closure_build_time

- Charter property 2 (PMS 8.1: a build tool must be usable, backlog
  #746): a runtime edge out of a package the plan builds with is a
  build-time need in fact, so the cut spares it.
- Backlog numbers removed from the comment (original text): Charter property 2 (PMS 8.1: a build tool must be usable): a direct runtime edge out of a package the plan builds with is a build-time need, so the cut spares it (one level, #764).

## fn build_time_in_fact_tree

- A tree shaped like backlog #746: `w746auto` builds with `w746help`,
  which needs `w746loc` at run time, which needs `w746get`.

## fn a_sub_slot_change_rebuilds_the_slot_operator_consumers_only

- PMS `dependencies.tex`, `sec:slot-dep`: a consumer is rebuilt when the
  plan moves the sub-slot its `:=` dependency recorded, and when the
  recorded sub-slot already differs from the installed provider's (an
  earlier move the plan leaves alone, backlog #741); a `:*` consumer,
  and one whose other recorded pins forbid the plan, are not.

## field World.node_atoms, World.atom_nodes (#772)
- Kept past `walk()` (it used to drop them after building `edges`): per node the build and runtime atoms with their `*DEPEND` bits, and per atom the slots the walk aimed it at. `late_build_needs` needs the atom, not only the edge, to ask whether an installed version meets it (version, slot, sub-slot, `[flag]` against the VDB `USE`). A slotless atom aims at one slot in a plan (`narrow_slotless`, the best) and at the installed visible slots in a check, which is why the `World::reached` doc says a `SlotSet` alone does not tell.

## fn analyse (moot rebuilds, #777)
- The loop used to only grow `rebuilds`. A rebuild seeded while the provider was still moving (`p569virt-1` on root `a10`) stayed a row after another seeded consumer's tree pin (`p573virt-1`, `=p569prov-5.42*`) kept the provider, although its binding was no longer stale: needless work (charter property 3). At convergence each rebuild the final scan no longer lists (`moot`) is tried out: walk and judge again without it, and keep the drop only when the new scan lists nothing outside the new set. Trying one at a time matters: `p573virt` is moot too (its binding is not stale once the provider stays), but dropping it moves the provider and makes `p569virt` stale again, so the trial fails and it stays (it holds the provider, backlog #790 keeps it as the rebuild that re-records the tree). `--emptytree` skips the trials (every kept package is a rebuild by definition). `judge` is the extracted scan (slot operators, `emptytree`, `newuse`), shared by the loop and the trials.
- Pins: `a_seeded_rebuild_whose_binding_stops_being_stale_is_dropped`; pmtest `test_777_*`, `test_773_*` (fast side now `{p573virt}` only). Evidence `LLM/evidence/02.777/before/`.

## fn held_by_rebuilds (#777)
- Charter property 5: a world package kept below its newest visible version only because the tree dependencies of a seeded consumer (a rebuild the walk of `@world` alone did not reach) rule the newest out used to carry no line. `SlotSet::held_back` (set in `reorder`) is the newest visible version when it is not the chosen one, with the atoms aimed at the slot it does not match; `World::held_by_rebuilds` keeps the slots where one of those atoms was asked for by a seeded rebuild. Requesters are `cat/pkg-ver` strings, not nodes, hence the prefix match on the node's `cat/pkg`. A hold by a walked package or the world's own atom is the user's own constraint and is not named. `plan_world::held_line` prints it after the stale-binding line. The recorded pin of an out-of-walk consumer that is not rebuilt (root `a10pin`) is not a requester at all: that is backlog #827.

## fn analyse (holds, #827)
- `analyse` runs `analyse_with` (the old fixpoint, now taking `holds`) and then, for each `World::holdable` consumer, a trial with its recorded pin atoms seeded as requesters (`walk` inserts the atom into `requesters` and the frontier, requested by the installed `cat/pkg-ver`). The trial is kept unless a slot of a provider the hold names ends `invalid`: that is a provider the plan's own new packages need at the new version (root `pull`: `p569pull-2` needs 5.44; the pin would leave no version), and the hold is dropped, so the old refusal line stays. The decision needs the whole walk (what the plan installs), which is why it is a trial and not a rule in `rebuild.rs`.
- Cost: one extra `analyse_with` per holdable consumer, zero when there is none (every root but the pinned-out-of-walk shape).
- Known limit: the seeded atom walks the dependencies of the version it matches (the installed provider), as the rebuild seeding already does for a seeded consumer's tree atoms; `World::walked` is taken from the first walk of each `analyse_with`, hold atoms included.

## fn analyse (hold movers, #841)
- Owner rule 2026-11-28 (the end state of a plan is consistent) reverses the #827 exception above: a hold is never dropped. After a trial seeds the hold, `hold_conflict` looks for a slot of a provider the hold names that ends `invalid`. Its atoms that the installed (held) version does not meet are the conflict; the requesters of those atoms (`cat/pkg-ver` of walked packages) are the movers, minus `@world`, hold consumers, rebuild nodes and versions already banned.
- The movers' versions go into `Pins::banned`; `Memos::visible` treats a banned `cat/pkg-ver` as invisible, so `process_atom` and `reorder` pick the next older version (the `pull` root: `p569pull-2` banned, `p569pull-1` accepted). The walk repeats until no conflict is left.
- A conflict with no mover (a world atom names the new version, or every requester is already banned) is a `HoldRefusal` in `World::hold_refusals` (`dropped`/`consumer`/`provider`), and `analyse` stops at it. A mover left with no chosen version is one too only when `Options::targets` names it (`is_target`).
- #1498: otherwise that package is a world member or a dependency, and it goes to `World::left_out` with the same three fields. The fast plan used to refuse the whole plan here; `emerge -u @world` (both solvers) goes on without the package, and charter property 1 allows that because nothing unmet is left. Properties 5: each is named with `hold_message` and listed in `--json`.
- The cascade: after the hold loop, `dependants` takes the requesters (`SlotSet::atoms`) of each left-out package whose atom no installed version meets, minus `@world`, hold consumers, kept installed versions and bans. They are banned and the walk repeats; one that loses its last version is left out too, under the same consumer and provider. Every round bans new versions, so it ends. The CLI never sets `targets`, so only tests reach the refusal through `is_target`.
- `Pins` bundles what `analyse_with`, `walk` and `judge` are told (holds and bans); `Memos::with_pins` keeps `Memos::new` under the argument limit.
- Known difference (not a regression): a package the plan still walks keeps its tree preference for a `||` arm that names the best provider, so root `pull` also lists `N p569core-1.0` (the `p569virt` `||` arm `~p569core-1.0`) that the default solver omits; the hold is not applied to arm preference. Same class as the #793 note in `rebuild.md`.

## fn Memos::with_pins, best_visible_in_slot (#843)
- `with_pins` replaces `with_banned`: besides the banned versions it records, per held provider, the atoms of the consumers that hold it. `best_visible_in_slot` skips a candidate of a held provider that does not meet them, so the `||` preference (`branch_preference_uncached`) is judged against the held version: on root `pull` the walked `p569virt-1` offers `=p569prov-5.42* ... ~p569core-1.0` and was resolved to the `p569core` arm because the best provider was 5.44, which the hold had already ruled out; the plan listed `N p569core-1.0` for nothing. The default solver never listed it. Unit test `a_branch_is_chosen_against_the_held_provider` (mutation: the held check disabled lists `w843alt`).

## fn analyse_banned (#845)
- `analyse` is `analyse_banned` with no ban. The ban list seeds `Pins::banned`, the set the hold retry already used, so a blocker owner's exact version is simply not visible to the walk (`Memos::visible`). Used only by `blockers.rs`.

## fn World::walked_holds, fn World::stuck_consumers (#1479)

A consumer the walk reaches from `@world` asks for its provider through its
tree atoms, so the slot ended `invalid` when another package asked for the new
version: no row for the provider and the other package planned anyway. Its atoms
now become a `Hold`, so the existing `hold_conflict` loop bans the other
package's version or refuses. `stuck` names the kept consumers of a slot held
below its newest version. Both ask `portage_repo::holder_follows`, so a
consumer with a `||` arm that accepts the new version (the fixture's
`p569virt`) is neither a holder nor named.

## struct PassedOver, field World.passed_over (#1509)

The `dependants` rounds after the hold loop ban a version that needs a left-out package. When an older one is left, the plan takes or keeps it, so the banned one is recorded and named. Packages with no version left are filtered out: `left_out` names them. The movers of the hold loop itself need the held provider; they are recorded too, with `held` set, and `needs` naming the provider (#1512).
