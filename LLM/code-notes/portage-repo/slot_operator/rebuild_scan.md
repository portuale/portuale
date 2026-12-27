# crates/portage-repo/src/slot_operator/rebuild_scan.rs
Rebuilds triggered by slot-operator dependencies.

## test stale_pin_stale_bound_consumer_rebuilds_with_one_entry_per_slot
- Backlog #738 plan-level pin (fixtures `dev-libs/w738prov`, `dev-libs/w738cons` in pmtest): installed provider at sub-slot 3 with 4 visible, installed consumer bound to `w738prov:0/3=`, tree ebuild `w738prov:=`, pool binary baked `0/3=`. `--update --deep --usepkg` for the provider settles `Complete` with no slot conflict, one merge-bound entry per `(cat, pkg, slot)`, provider `Upgrade 3 -> 4`, consumer `Reinstall` with `slot_operator_rebuild: true` and the `abi_rebuilds` pair.
- The consumer stays outside the walk here (world holds the provider only), so the stale-pin arm files the schedule (restart 1, pair present). A world-member consumer instead takes the in-walk required-set repair: same healthy outcome, but no pair, no marker, no restart -- that path is not this pin.
- The stale pool binary bakes `w738prov:0/3=`, which cannot match the merged provider `0/4`; the update probe (`_slot_operator_update_backtrack`) masks it in the same step and the source ebuild, which binds `:=`, supplies the rebuild.

## fn slot_operator_rebuild_scan
- Portage `_slot_operator_trigger_reinstalls` (`_emerge/depgraph.py:3089-3132`): the post-walk scan for consumers needing a slot-operator rebuild, with a same-slot arm (bound sub-slot moved under a replacing provider) and a new-slot arm (bound slot abandoned for a fresh one).
- `new_slot`: cp -> (new version, new slot, new sub-slot) for every entry that replaces an installed version in that slot. `new_slot_fresh`: the same for every entry merged into a fresh slot (no installed instance there) -- Portage's `_get_installed_best` empty-`myinslotlist` case, rendered `[ebuild N]`. A provider that moves slot only ever arrives via `new_slot_fresh`; the update probe's new-child-slot arm (`:3121-3126`) prefers these, falling back to `Upgrade`/`Downgrade`/`Reinstall` entries in a slot the consumer is not bound to (same Portage candidate loop).
- Portage only rebuilds consumers of a package this run actually leaves at a new slot.
- Backlog #303: under `--update`, a non-requested provider the pass *downgraded* was held back by an installed consumer's built `:=` pin (the pass picked the older sub-slot the consumer is bound to). Portage's first pass does the same, then `_slot_operator_update_probe` (`depgraph.py:3131`) finds the installed instance as the missed update and backtracks to replace the consumer.
- `--emptytree` skips the whole installed-consumer scan, not only the stale-pin arm: Portage never selects an installed package there, so `_slot_operator_update_probe` files nothing. With only the stale-pin arm gated, `emerge -pe @system` added four packages Portage does not list (`postgresql`, `rust`, `wine-staging`, `python`) and marked `openssl`/`ffmpeg` `r` once a reverse-dependency pin had restarted the search.
- `installed_by_cp`: the update probe's superseded child (`dep.child`) is the installed instance in the consumer's bound slot, looked up per built atom.
- #65 S2: every cp this pass actually walked (any outcome, installed nodes included). Portage only registers a slot-operator dep for a *built* parent's `DEPEND`/`BDEPEND` when the walk reaches it non-optionally (`_add_pkg_deps`' `optional=pkg.built`, `depgraph.py:4277/4287` combined with `dep.want_update`, `:3802-3806`), so a consumer that complete mode merely *reaches* (`slot_op_reachable`) never rebuilds through a build-time key. The world shape still qualifies: there the consumers are walked nodes (complete-mode seeds), not reachability-only. `RDEPEND`/`PDEPEND`/`IDEPEND` keep the wider `reachable` gate.
- #24 S5 scoping: the post-walk vdb scan stays behind the `reachable` gate (complete mode) for the same-slot arm. The #211 new-slot arm additionally accepts walked consumers: Portage registers slot-operator deps for every walked parent (`_add_pkg_deps`), and the update probe's own gate is `want_update`, not reachability -- an empty world (the conflict-mass shape) leaves `reachable` empty while the installed consumers sit in the graph as walked nodes. The `_slot_change_probe` half is *not* complete-mode gated in Portage (its first trigger arm runs for any merge-bound parent, 3103-3107).
- #211 R2: the update-probe refusal parents (Portage `_slot_operator_check_reverse_dependencies`, `depgraph.py:2472`). Collected once per scan; the per-edge verdict reads the replace set as it grows (see `probe_refused` in abi_probe).
- #288: Portage records the arguments as parents too (`_add_parent_atom`), so an argument pin vetoes a provider candidate it does not match.
- #268 cut (a): the requested cps Portage's `--update` greedy expansion actually pins (`greedy_pinned_cps`). Collected once per scan; the #252 gate reads it per edge.
- #268 cut (b): per-(provider, bound-slot) memo for the revision check (tree metadata + effective-USE walks, so not recomputed per consumer edge).
- #65 S1/S2 dep keys: Portage empties a built package's DEPEND/BDEPEND when bdeps is not y/auto, and only the consumers the walk reached non-optionally can fire through them.
- #269 display rule: only the same-slot arm contributes display pairs.
- Disclosed approximation: `merge_bound` is keyed by cp, not by slot (`rebuild_scan.rs:123`), and keeps the first merge-bound entry's version, so a cp with two merge-bound slots would report the wrong provider version; no fixture has that shape and the display pair only reads the version. The candidate ordering is the scan's own (`New` entries first, then `Upgrade`/`Downgrade`/`Reinstall`), not Portage's full `_iter_similar_available` order.
- #211 R2: Portage `_slot_operator_check_reverse_dependencies` (`depgraph.py:2472-2573`, gates `:2622`/`:2738`) refuses the whole replacement when the fresh candidate violates another parent's atom -- on both arms alike.
- #24 S5 tail: the slot-move-without-revbump arm (bug 456208). The #212 binary arm rides the same call and reports stale binaries into `masked` for `collect_feedback`'s `slot_operator_mask_built` records.
- #72 B3: a removal installs nothing, so it is not "in graph" for the slot-operator rebuild scan (Portage only rebuilds consumers of a package this run actually leaves at a new slot).
- #269: Portage's probe ranges over every *available* package (`_iter_similar_available`, `depgraph.py:3015-3057`), not just the scheduled entries: a provider upgrade nobody pulled in (the `mmcons` shape) still rebuilds the consumer. Ebuilds only: a binary candidate has no ebuild-visibility verdict at this layer (cut, same direction as the old miss). Visible ones only (Portage's `_pkg_visibility_check`), highest first like the walk's own selection; versions already installed are not updates (Portage's `pkg.installed` skip).
- #24 S5: Portage `_slot_change_probe` (`depgraph.py:2317-2359`), the slot-move-without-revbump arm (bug 456208). Runs even when the vdb scan above is gated off (Portage's first trigger arm is not complete-mode gated) -- see the helper's own doc comment. The #212 binary arm rides the same call and reports stale binaries into `masked` for `collect_feedback`'s `slot_operator_mask_built` records.
- Stale-pin arm scope: under --update every installed consumer
  the run does not merge, except one the pass already walked
  outside any scope: its own entry governs, so a walked
  consumer the pass keeps as-is stays out. Otherwise only one
  outside the walk (the #744 shape -- the provider move itself
  is checked per atom, since an unchanged provider still
  leaves a stale final).
- A merge-bound consumer is already merging, so it contributes the
  display pair only (no schedule, no child filing). The stale-pin
  arm still files an unmerged consumer no arm above reached: its
  own walk re-binds nothing. The display pair is re-emitted on
  every pass (like the same-slot arm's): the fold path files the
  schedule but drops the pair, so only the settling pass's pair
  names the parent (`assemble_result` reads it into required_by).
  Re-emission also covers an already-scheduled consumer its scope
  no longer reaches (a walked consumer the pass keeps filed but
  unscoped): scheduling stays scoped, naming does not.

## fn slot_op_edge_for_atom
- #269: Portage's update probe ranges over every *available* package (`_iter_similar_available`, `depgraph.py:3015`), not just the scheduled entries, so the new-slot arm can fire with both maps empty (the `mmcons` shape: no pass schedules the provider, yet the probe finds it among the available packages). The arm itself still needs `want_update` (the per-candidate gate), which is exactly `update || provider requested`.
- Same-slot arm scope (frozen): complete-mode reachability only. New-slot arm scope (#211): reachability or walked this pass. Merge-bound consumers stay out of the *replace set* (the `in_graph` rule): their live `:=` re-binds through their own walk and their vdb is rewritten at merge, so no reinstall is needed (Portage's not-installed-parent disjunct would probe them; the refusal half of that probe is v2 `#24b` remainder either way). #601: an upgrading merge-bound consumer still contributes a *display* pair -- Portage's `_compute_abi_rebuild_info` walks `_slot_operator_deps` and accepts the merge-bound replacement of the installed parent (`depgraph.py:1076-1090`), which is the cell's 48-vs-34 row gap; only `abi_rebuilds` grows, the replace set is unchanged. Unlike the same-slot arm the new-slot arm needs no scheduled entry -- the outer `want_probe` gate already covers that.
- #211 (v2 `#24b`): Portage `_slot_operator_update_probe` with `new_child_slot=True` (`depgraph.py:3121-3126`, bug 486580): an installed consumer whose built `:S/SS=` dep is bound to a slot the provider no longer occupies rebuilds against the fresh slot. Candidates are the fresh (`New`) entries first, then `Upgrade`/`Downgrade`/`Reinstall` entries in a slot the consumer is not bound to -- but only while no greedy request-argument pin covers the bound slot (the #252 gate): Portage's candidate loop (`_iter_similar_available`, `:2660-2695`) ranges over every available package, yet the reverse-deps gate refuses each off-slot candidate against the `P:S` arg, so a bound-slot mismatch on a requested provider's upgrade probes nothing (entries at the bound slot stay with the same-slot arm above). First acceptable candidate wins, gates and R2 refusal per candidate.
- #252: Portage's greedy request-argument pin. Under `--update` Portage expands a directly-requested cp into per-slot arg atoms (`_select_files`, `depgraph.py:5380`, via `_greedy_slots`, `:5896`): every installed slot below the highest visible slot gains a `cat/pkg:S` arg recorded on the installed instance in S (`_add_parent_atom`, `:4136`). The update probe's reverse-deps gate (`_slot_operator_check_reverse_dependencies`, `:2472-2538`) checks the fresh candidate against those too, and a non-`Package` parent goes straight to the atom match (`:2487-2541`) -- so every candidate in another slot is refused, the probe returns None, and the replace set stays empty.
- #252 evidence: probed on Portage 3.0.82.2 (host staged-fixture probe 2026-09-29, plus a vendored-`ResolverPlayground` spy run): on the `mmprov` shape (`mmprov` requested, consumer bound `0/1=`, upgrade `1/1 -> 1/2`) both `new_child_slot` forms return None -- the `mmprov:0` arg kills the slot-1 candidates -- and only `mmprov-3` merges. Without the pin (provider not requested, bound to the highest slot, or no `--update`) the arm fires as before.
- The pin is recorded per installed instance, but the edge already carries its bound slot (`a_slot`), and every candidate this arm keeps sits in another slot -- so a pin on `a_slot` refuses the whole edge.
- #268: both cuts are now modelled. (a) The pin only exists when the request atom spans slots (`greedy_cps` -- Portage `_greedy_slots`' own single-slot emptiness): an explicit slot or exact-version request pins nothing, so the arm fires. (b) The pin must survive the greedy revision with blocker lookahead (`greedy_pin_survives_revision`): a discarded pin refuses nothing, so the arm fires and the old slot is uninstalled instead of updated. Still cut: the pairwise lower-version discard among two or more greedy packages (needs three installed slots).
- #288 detail: an installed provider instance in another slot that an argument names is a graph package (Portage selects it for the argument), hence a probe candidate the argument itself accepts: with `=mmprov-2` the rebuild proceeds against it, while `=mmprov-1` (the bound slot's own instance) leaves no other-slot candidate the argument accepts.
- #269 detail: the `mmcons` shape (a provider upgrade nobody pulled in still rebuilds the consumer). A binary candidate has no ebuild-visibility verdict at this layer (cut, same direction as the old miss).
- The superseded child: Portage `pkg < dep.child` skips downgrades; equal versions -- a slot move without a revbump -- probe.
- `want_update` stand-in (Portage `:3805-3809`): `--update`, or the provider itself is directly requested (Portage's arg-chain disjunct). The registration-time complete-mode/depth nuance is not modelled.
- A `replacement_parent` must exist: with no visible tree candidate the forced reinstall would dead-end (Portage finds no replacement and does nothing).
- #304: a replacement parent whose own atom accepts the new slot must exist (`replacement_parent_accepts`).
- #269 backtrack shape: Portage's `_slot_operator_update_backtrack` (`depgraph.py:2442`) files the child (provider) reinstall only when `new_child_slot is None` -- the new-slot arm records the consumer alone, so only the same-slot arm contributes `(provider, consumer)` display pairs (Portage's `_forced_rebuilds`, what renders the provider `r` and the `causing rebuilds` block). The consumer itself is scheduled on both arms alike.

## type SlotOpRebuildScan
- The consumer `(cat, pkg)` replace set is Portage `_slot_operator_replace_installed`; the display pairs are Portage `_forced_rebuilds` (what `_show_abi_rebuild_info` renders); the stale-binary triples feed `collect_feedback`'s `slot_operator_mask_built` records (Portage `_slot_change_backtrack`, backlog #212 v2 `#24c`).

## gate threading (#571)
- `SlotOperatorRebuildScanArgs`, `SlotOpEdgeCtx`, `ReplacementAcceptsArgs` and the `highest_visible_slot`/`greedy_*`/`replacement_parent_accepts` sites carry the gate.

## block merge_bound_consumer in slot_operator_rebuild_scan

The pair for a consumer merge-bound for a plain upgrade is listed even when the
consumer is not in the slot-operator replace set. Portage only lists a pair
whose parent is in its force-reinstall set (`_compute_abi_rebuild_info` reads
atoms from `force_reinstall` initial args only), so it prints no block for such
a consumer. Backlog #675, withdrawn 2026-11-10 as a charter difference (the
plan is right; only a redundant "causing rebuilds" block). If wanted, gate the
pair on `GraphResult::slot_operator_replaced`.


## fn stale_pin_for_consumer (multi-provider)
- Follow-up: the arm collects *every* stale pin of the consumer and gates each independently (replacement accepts/parent/naming/probe per provider); one surviving pin schedules the consumer, and each surviving pin earns its own display pair. Previously it stopped at the first pin found, which could miss a repairable binding behind an unrepairable one.

## fn stale_pin_for_consumer
- #741/#744 S2: the stale-pin third arm. A kept consumer whose recorded `:slot/sub-slot=` no longer matches the final provider version is scheduled even with no provider entry in the pass (the already-stale shape: the final version is the run's move from `new_slot`/`new_slot_fresh`, else the installed VDB instance in the bound slot). Unlike the new-slot arm it contributes a display pair (see below).
- Scope: under `--update` every installed consumer the run does not merge, except one the pass already walked outside any scope (its own entry governs, so a walked consumer the pass keeps as-is stays out -- the `massm`/`massn`/`masso` bound-slot-mismatch test pins this: `masso` is walked and unscoped, so the third arm must not schedule it). Without `--update` only one outside the walk whose provider moves (the #744 shape; the move itself is checked per atom, since an unchanged provider still leaves a stale final). Under `--emptytree` the arm stays out entirely: Portage files no slot-operator rebuild there (`depgraph.py:7917-7925`; `assemble_result` drops the pairs by the same rule), so a filed entry could never gain a parent. New `empty` flags on `SlotOperatorRebuildScanArgs` / `SlotOperatorRebuildEntriesArgs` (from `ctx.empty` / `req.empty`) carry the mode.
- Key rule: runtime keys always; build-time (`DEPEND`/`BDEPEND`) keys only for a walked consumer when build-time deps are on or a source build can happen anyway (`walked && (with_bdeps || !usepkg)`). Portage registers a built parent's slot-operator dep only when the walk reaches it non-optionally (an unreached consumer's build-time pin never fires -- the oneshot-argument half of the with-bdeps oracle shape); `--usepkg` alone, with binaries instead of source builds, keeps the arm to runtime keys everywhere. On this host `-uDN --getbinpkg=n` builds from source, so walked BDEPEND-only consumers (the 23 `go` holders) do fire; under `--usepkg` they stay out.
- Gates in the code's order: some ebuild of the package exists (`repo_candidates`, any slot, masked included, behind the category allow-list); the §2.3 hold-back check on the recorded non-`:=` atoms (selected arms via `selected_parent_atoms`, matched with `match_from_list` against the final-version candidate string); the consumer's own live atoms accept the final version (`replacement_accepts`); some replacement parent names the provider and accepts it (`replacement_parent_accepts`); the consumer's own tree ebuild still names the provider under the current effective USE (`replacement_names_provider`); and no earlier scheduling (`!probe_refused`; `probe_refused` still vetoes) -- a rebuild re-records the live dependencies, so a tree that dropped the dep has nothing stale to repair (the revdepslotconsumer shape: recorded `0/1=` but an empty tree RDEPEND schedules nothing). A consumer with no ebuild at all is named (see the #768 bullet below); one any later gate skips stays out silently. A `:=` trigger is judged by the sub-slot compare only and is skipped in the hold-back check: the matcher enforces recorded-sub equality (`portage-dep` `matches_slot`), so it would refuse every stale binding.
- The display pair (provider final `cat/pkg-ver`, consumer filed `cat/pkg-ver`) is what `assemble_result` reads into `required_by`: without it the filed entry joins the walk as a parentless root and the output invariants fail (`not requested and required_by is empty`). Only a genuine version change gets one: for an already-stale binding the provider stays put, and Portage prints no block for that shape (the unsatisfied-oneshot oracle pins the bare row). The consumer side names the version the plan installs for it (the entry's, when the settling pass already filed it -- version selection may upgrade a forced reinstall past the installed version), else the installed one. The pair is re-emitted on every pass even for an already-scheduled consumer (scheduling stays scoped, naming does not): the fold path files the schedule but drops the pair, so only the settling pass's pair survives to the plan.
- #741/#744 S2 guard: the p698 co-upgrade survives because the third arm refuses `p573virt`, whose recorded `=dev-libs/p569prov-5.42*` forbids the chosen 5.44 -- checked on the *recorded* atoms (the tree pin alone would also refuse it via `replacement_accepts`, but a consumer with no visible tree ebuild at its installed version accepts vacuously there, so the recorded check is the real guard). The four p698 tests (`p727_a_plain_request_leaves_the_provider_where_it_is`, `p713_co_upgraded_holders_name_the_provider_as_parent`, `holders_with_a_route_join_the_upgrade`, `p728_a_rebuilt_package_moves_to_its_best_visible_version`) pass unchanged.
- #768 (owner Q2(b), 2026-11-16): the no-ebuild consumer is named. The check keeps its place before the hold-back check and now pushes a `StalePinRefusal { no_ebuild: true, atom: <first stale := token>, provider: <final provider cpv of that edge> }` (`StaleEdge::atom` carries the token) instead of returning silently; `show_stale_pin_refusals` prints the "no ebuild of it is left to rebuild it from" row and `--json` adds `"reason":"no ebuild"` to such rows only. The shared-fixture cell `test_651_bare_request_with_transient_merging_seeds_the_fall_through` moved by that NOTE (`dev-perl/p651pin-1`).
- A4 is kept on purpose (owner Q5(c)): under `--usepkg` the resolver does not read `DEPEND`/`BDEPEND` of a consumer, while the fast plan does. `--usepkg` can mix prebuilt and to-be-built packages, so a clean rule would hold only for `--usepkgonly`. Pinned by `test_plan_world.py::test_766_the_known_differences_are_pinned_exactly[bdw-usepkg-A4]`.
- #773 (owner Q1 option A, 2026-11-22; since #1079 `replacement_accepts` also rejects a tree atom the installed provider matches, and `repairable` skips it when the provider replaces an installed slot, see the #1082 follow-up below): `SlotOperatorRebuildScanArgs::tree_pin_refuses`, set only by `slot_operator_rebuild_entries` (the pubgrub bridge; every other caller passes `false`). With it set, the arm asks the consumer's *tree* ebuild at its installed version (`tree_held_back`, right after the recorded-atom `held_back` check) and refuses, by name, a rebuild that a tree atom on the provider rejects. Cause: `replacement_accepts` drops every tree atom that matches the *installed* provider (`!atom_matches_installed_instance`), so `=dev-libs/p569prov-5.42*` constrains nothing once the plan has moved the provider, and `replacement_parent_accepts` returns true as soon as one tree atom (`dev-libs/p569prov:=`) accepts the candidate. On the default solver the scheduled rebuild becomes a walked node of the next pass and its tree pin conflicts there (WARNING, provider held back); the bridge re-drives no pass, so without the flag it merged `p569prov-5.44` and rebuilt `p573virt-1` against a pin that forbids it (root `a10`). Result on `a10` under pubgrub: `U p569prov-5.44`, no `rR p573virt-1`, `p573virt-1` joins the stale-binding NOTE (`its dependency =dev-libs/p569prov-5.42* is not satisfied by dev-libs/p569prov-5.44`). The default solver and the fast plan hold the provider back instead (option B, residue #791, depends on #781).
- #773 why `selected_parent_atoms` and not `provider_atoms`: each `||` group counts through its chosen arm only; `provider_atoms` flattens every arm (the #781 trap, where an `||` arm on another package is ignored). `replacement_accepts` and `replacement_parent_accepts` are deliberately not edited: both serve the default solver's probes (#618) and their blind spot only hurts where the rebuild is never walked again.
- #773 known limit (review F11, filed under residue #781 at close-out; do not widen the check): `selected_parent_atoms` picks an `||` arm in-graph first, then installed. When the arm that would accept the new provider names a package the pubgrub plan does not merge, the check refuses, although the default solver would pull that package in and rebuild. The witnesses are safe: on root `pull` pubgrub's plan has `N p569core-1.0` (captured 2026-11-22).

## struct SlotOpRebuildScan
- #741/#744 S2: the former 3-tuple is a struct with `scheduled`, `abi_rebuilds`, `masked`, and `refused` (`Vec<StalePinRefusal>`), so the refusal is a named field rather than a fourth tuple slot. #761: `refused` now reaches `GraphResult::stale_pin_refusals` and the pretend NOTE (a refused consumer is still not scheduled). #765: the pubgrub bridge's `slot_operator_rebuild_entries` keeps the settled scan's `refused` too. Five call sites updated (`assemble`, `slot_conflict_backtrack`, `unsatisfied_dead_end`, `eliminate`, `tests/eliminate`) plus the `tests/rebuild_scan.rs` destructures, mechanically mapped positionally (`scheduled`, `abi_rebuilds`, `masked`).

## struct StalePinCtx
- #761 split of the former ~230-line `stale_pin_for_consumer` behind a 25-field argument struct: `StalePinCtx` holds what one scan pass knows (shared with `installed_final`, the former free `stale_installed_final`), `StalePinOut` what the arm files, and the steps are methods (`stale_edges`, `held_back`, `repairable`, `file_pairs`). `run_move` is the hoisted `new_slot.get(cp).or_else(|| new_slot_fresh.get(cp))`, which also removed the `.expect("provider moves this run")` in the hold-back loop. No output moved. Where the old comments carried history: the `--emptytree` exclusion is Portage `depgraph.py:7917-7925` (no slot-operator rebuild is filed there); the oneshot-argument half of the with-bdeps oracle and the 23 `go` holders explain the build-time key rule above; the p573virt shape (`slot_operator_rebuild_scan_does_not_schedule_a_consumer_whose_dependency_forbids_the_new_version`) is the hold-back refusal; the #744 shape is the "outside the walk, provider moves" case.
- `held_back` is the Section 2.3 check: a rebuild may not hold a package back, so every recorded non-`:=` atom naming a provider this run moves must match the final version, and the first that does not is the refusal (`StalePinRefusal`).
- Comparison with the fast plan (`portage-world/src/rebuild.rs`): the same rule over a different data model (the plan's `World` slots and recorded-USE reduction there; graph entries, replacement gates and the probe veto here). Not a duplicate to merge without a design decision. #766 took it (owner, 2026-11-16): keep both, pin their agreement and differences in `test_plan_world.py::test_766_*` and the crosscheck's judge lines, change no behaviour (X, one shared `StaleRule`, would force user-visible text choices; residues #768-#770). The resolver additionally gates on `update`/`moved`, scope and `probe_refused`, the fast plan additionally refuses a consumer whose recorded text does not reduce, or that has no slot in its walk (not reached from `@world`: the `None` provider; this is the "no visible ebuild" text).

## fn replacement_names_provider

- Whether any replacement ebuild for the consumer names the provider in an
  atom its *current* effective USE selects. A rebuild re-records the live
  dependencies, so a tree that no longer names the provider has nothing
  stale to repair; Portage's probe never fires for such a consumer either
  (it pairs only a provider that is a child of the replacement, so the
  #254 USE-conditional-off shape keeps its unsatisfied-probe rebuild but
  prints no block).

## fn (see source)

- `--emptytree`: Portage files no slot-operator rebuild there
  (`depgraph.py:7917-7925`), so the stale-pin arm stays out.

## fn held_back
- #793: a selected recorded atom that `tree_route_atoms` over the same recorded texts does not return for its provider (it comes from a `||` group with an arm on another package) holds nothing back; the tree decides (`repairable`, then the walked rebuild on the default solver or `tree_refusal_fix` on pubgrub). A plain recorded pin and a version-only menu (`|| ( =p-5.42* =p-5.40* )`) still hold back with the same atom text. The walk runs only for a provider this run moves. `selected_parent_atoms` and `tree_route_atoms` both reduce through `reduced_dep_tree`, so equal atoms are equal strings; no `evaluate_atom_conditionals` is needed.
- Owner decisions 2026-11-28: Q1 (A) on both solvers, Q3 only `held_back` is touched (not `selected_parent_atoms`, which also feeds `tree_held_back`, veto parents and the ABI probes; residue #832), Q2 the #761/#765 witness is a scratch ROOT with `p698reinst-1` recording the plain pin.
- Pubgrub needs two bridge changes (see `solver_bridge.rs` `HolderFix::withheld`, `tree_refusal_fix`): a provider kept without a note must also withdraw the arm asks made for its move (else `p569core-1.0` stays in the plan for nothing), and the consumer is filed as parent of its arm ask (else the rebuilt entry has empty `required_by` and the output invariants fail).
- Portage comparison pins that moved because of this are documented in `t2_swap_slotop_follows_through_the_or_arm` and `consumer_pin_conflict_waits_for_a_missing_dependency` (restart counters, efficiency only).

## block stale_scope in slot_operator_rebuild_scan
- Under `--update` the stale-pin arm takes every installed consumer the pass has not walked, reachable or not (the #761/#765/#766 pins repair or name an orphan's stale binding too). A consumer in `dropped` is the exception: the required sets reached it before the pass, only through a package the pass replaces, and the new version of that package no longer needs it (backlog #1068). It is no graph node, so rebuilding it would pull its tree pins into the plan (`kwin-x11-6.7.6` and `=libplasma-6.7.6*` against libplasma 6.8.4). Narrowing the arm to "reachable only" instead broke the orphan pins, which is why the exception is a named set.

## struct RebuildSlots (#1078)
- Every consumer arm records the installed consumer's slot (`stale_pin_for_consumer` and the same-slot/new-slot scheduling); a provider joining its child (`provider_joins`) and a cp the slot-change probe adds are any-slot. A consumer with no ebuild in its slot is any-slot too: its slot seed would find nothing (`emerge: there are no ebuilds to satisfy "dev-libs/p1070cscc:0"` broke `test_1070c_..._does_not_pin`), the bare seed keeps the installed package as before.

## fn slot_operator_rebuild_scan same-slot scope (#1080)
- `same_slot_scope` also takes a merge-bound consumer (an upgrade this run makes). Since `e30656d9` (#1068) `assemble_result` scans with the live reachable set, and on `test_oracle_slotop_complete` / `_runtime_pkg_mask` `socb` was reachable only through the replaced `socmeta-1`, so the `causing rebuilds` block lost `socb-2`. A merge-bound consumer only adds the display pair (`if !survived || merge_bound_consumer { ... continue }`), never a schedule. Oracle: ResolverPlayground on upstream `test_slot_operator_complete_graph.py` lists B-2 and D-1 under foo-2.

## block kept providers in slot_operator_rebuild_scan

Backlog #1200 (2026-12-24). A provider reinstalled at the slot and sub-slot it
already has no longer fires the same-slot arm. PMS (slot operator dependencies)
gives `:=` its "will break" meaning for runtime dependencies only, and a
rebuild of the provider changes nothing about an older stale binding. The arm
fired for `dev-vcs/pkgcruft-git` (`DEPEND=libgit2:0/2.0=`, libgit2 1.9 rebuilt
in an intermediate pass) without the `libraries_still_provided` check the
stale-pin arm has; the consumer then stayed in the replace set. A stale binding
is left to the stale-pin arm. Only the same-slot arm changed; the new-slot arm
and the stale-pin arm are as before. A provider whose sub-slot really moves
still rebuilds its consumers, build-time keys included (static linking).
Pin: `test_1200_reinstalled_provider_keeps_build_binding.py`.

## fn StalePinCtx::libraries_still_provided

Backlog #1082 (2026-12-20). The stale-pin arm under `--update` took every installed
consumer outside the plan, so `dev-db/postgresql:17` and `dev-lang/rust:1.98.1`
(bound to `openssl:0/3=`, openssl now `0/4`) were built from source although
`openssl-compat` still provides `libssl.so.3`. Portage lists neither (no graph
node). Owner decision: option (b). A consumer whose vdb `REQUIRES` is not empty
and whose every `arch: soname` is in the union of the installed `PROVIDES` keeps
working, so the arm skips it (charter property 1 holds; a source build is pure
cost). A consumer with no `REQUIRES` is not skipped (scripts, python-bound
packages: no soname says the binding is harmless). The provided set is built on
first use. Known limit: a provider the same plan removes still counts as
providing. Pin: `test_1082_stale_binding_with_provided_libraries.py`.

## fn StalePinCtx::repairable

Backlog #1082 follow-up (2026-12-20). After #1079 `replacement_accepts` also rejects a tree atom the installed provider matches (`=p569prov-5.42*` against 5.44). For an out-of-walk consumer whose provider replaces its installed slot this made the stale arm drop the consumer silently, so the default solver moved the provider and rebuilt an unrelated virtual (`test_773_*[default]`, `test_791_*[default]` failed). The consumer must be scheduled so the next pass meets its pin and holds the provider back (the mechanism #773 documents). So `repairable` skips the `replacement_accepts` veto when `edge.final_slot` is an installed slot of the provider (`replaces_installed_slot`); a fresh slot (the gimp/gexiv2 case of #1079) keeps the veto.

## fn binds_sub_slot
- Backlog #1088: the #303 missed-update model (a downgraded non-requested provider is stored under the replaced version's sub-slot) fits only a downgrade forced by an installed holder bound to the new sub-slot. Applied to a downgrade no such holder forced, it made a holder bound to the replaced sub-slot look fresh, so `--update` dropped its rebuild while Portage's `_slot_operator_trigger_reinstalls` (`depgraph.py:3104`) plans `rR`. Now the model applies only when `binds_sub_slot` finds such a holder. Residue: mixed holders (#1090).

## fn slot_op_edge_for_atom real_move (#1090)
- Backlog #1090: with one holder bound to the new sub-slot (the #303 missed-update model) and another bound to the replaced one, the single `new_slot` entry carries the replaced sub-slot, so the second holder looked fresh. `real_move` keeps the genuine move of such a provider; a holder bound to the replaced sub-slot is judged against it. Portage `_slot_operator_trigger_reinstalls` (`depgraph.py:3104`) compares every installed holder with the graph's sub-slot. Pin: pmtest `test_1090_mixed_holders_of_a_downgraded_provider.py` (the pinning holder is installed but outside world, as the walk would otherwise rebuild the old holder through the pin's own entry).

## fn stale_pin_for_consumer (`merging` flag, #1219)
- A consumer this pass already installs with a new build (a merge-bound entry in the same main slot) is merging; its stale-pin arm still files the display pair (needed by the bridge's two-pass rebuilds, pinned by `pg780_bridge_files_the_display_pair_of_a_holder_rebuild`), but does not file a refusal naming it. A no-ebuild consumer the plan reinstalls is not reported in the stale-binding NOTE.
