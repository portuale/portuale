# crates/portage-repo/src/tests/rebuild_scan.rs
Slot-operator rebuild-scan pins: pin-forced downgrades, new-slot arm, refusal vetoes.

## fn slot_operator_rebuild_scan_treats_a_pin_forced_downgrade_as_a_missed_update
- Backlog #303: the provider is held back by an installed consumer's built `:=` pin. Portage's first pass makes the same downgrade, then `_slot_operator_update_probe` (depgraph.py:3131) finds the installed instance and backtracks to replace the consumer.
- Expected value: host Portage on `-uDN sys-apps/systemd` (libfido2 `rRg`, libcbor kept at the installed 0.14); see `LLM/backlog-tasks-2026-10.md` #303.

## fn slot_operator_rebuild_scan_flags_only_the_stale_bindings
- Backlog #24 S3: a cp already in `already` stays reported even once in the graph as the rebuild this scan asked for last pass -- that is how `abi_rebuilds` survives to the settling pass.
- The `--solver=` bridges keep the pre-S3 synthesiser.
- The S5 probe (backlog #24 S5, the slot-operator-dep probe) is not complete-mode gated, but `bar`'s upgrade carries no unbuilt `:=` dep, so nothing fires in the not-reachable leg.

## fn slot_operator_rebuild_scan_schedules_consumers_of_a_slot_moving_provider
- Backlog #211 (v2 `#24b`): the new-child-slot arm (depgraph.py:3121-3126, bug 486580). Guards: a superseded installed child in the bound slot, a higher (or equal) version, `--update` (or a directly-requested provider), and a visible tree candidate for the consumer.
- Backlog #269: the new-slot arm files the child (provider) reinstall only when `new_child_slot is None` (Portage `_slot_operator_update_backtrack`, depgraph.py:2442); Portage's `_forced_rebuilds` stays empty (no provider `r`, no `causing rebuilds` block).
- Backlog #252: with `--update` and the provider directly requested, Portage's greedy request-argument expansion pins the installed slot (`massb:1`); the update probe's reverse-deps gate refuses every slot-2 candidate, so the replace set stays empty. Probed on Portage 3.0.82.2: the `mmprov` shape merges only the provider upgrade. Same call as `via_arg` with `update` on.
- The downgrade arm: with `massb-2.0` on the tree the probe fires through it (Portage ranges over every available package, highest acceptable wins, #269); the graph's downgrade entry does not veto that. Pure downgrades never probe.
- #269: Portage's `_slot_operator_update_backtrack` (`depgraph.py:2442`) files the child (provider) reinstall only when `new_child_slot is None` -- the new-slot arm records the consumer alone, so it contributes no `(provider, consumer)` display pair (Portage's `_forced_rebuilds` stays empty: no provider `r`, no `causing rebuilds` block).

## fn slot_operator_rebuild_scan_pin_gate_cuts_probe
- Backlog #268: the `#252` pin gate at scan level. Scratch `massb`/`massc` shape with a twist: the tree's highest package `massb-2.0` (`2/2`) soft-blocks the bound slot (`RDEPEND="!dev-libs/massb:1"`), so Portage's greedy revision with blocker lookahead discards the `massb:1` pin and the probe fires; the request atoms are explicit (`massb:2`, `=massb-1.0`-style), spanning a single slot and pinning nothing. Every call schedules the consumer alone (no display pair -- the new-slot arm, #269).
- Since #288 an exact-version atom is an argument parent of its cp: Portage's update probe refuses every candidate it does not match (`=massb-1.0` vetoes the new-slot `massb-2.0`; Portage 3.0.82.2 merges nothing for the `mmprov` twin, probe `D-arg-pin`).

## fn slot_operator_update_probe_refusal_vetoes_both_arms
- Backlog #211 R2: Portage `_slot_operator_check_reverse_dependencies` (depgraph.py:2472-2573, gates `:2622`/`:2738`). A parent whose pin the candidate still satisfies (built `:S/SS=`, relaxed to `:=`) never vetoes; neither does the consumer itself (Portage's `replacement_parent` skip), an out-of-scope parent Portage never walks, a parent this run replaces, or an excluded one (Portage's `excluded_pkgs` skip).

## fn slot_operator_new_slot_arm_probes_bound_slot_mismatched_entries
- Backlog #211 item 2: `Upgrade`/`Downgrade`/`Reinstall` entries. Portage's candidate loop (`_iter_similar_available`, depgraph.py:2660-2695) ranges over every available package, not only fresh-slot merges.
- #269: the new-slot arm records the consumer alone (Portage's `_slot_operator_update_backtrack`, `depgraph.py:2442`), so the bound-slot-mismatched `Upgrade` entry schedules `massn` with no `(provider, consumer)` display pair.

## fn slot_operator_new_slot_arm_needs_a_replacement_atom_that_accepts_the_new_slot
- Backlog #304: Portage `_slot_operator_update_probe` (depgraph.py:2667-2760). `pinned`'s current ebuild says `dev-libs/massm:0=`, so a slot-1 `massm` can never be pulled in by rebuilding it (host: `gnome-keyring`'s `gcr:0/1=` vs the installed `gcr:4`, expected value from Portage -- no rebuild); `open`'s says `dev-libs/massm:=` and does rebuild.

## fn slot_operator_rebuild_scan_honours_with_bdeps
- Backlog #65 S1.
- Bdeps on (`--with-bdeps=y` / the default without `--usepkg`) but consumers only reachable, not walked: S2 keeps the build-time keys off. Portage's complete-mode-only reachability never probes an installed parent's optional build-time dep (depgraph.py:3114,3802-3806,4277/4287).
- The slot-change probe (`slot_operator_slot_change_probe`) reads merge-bound parents' tree metadata, not the vdb.
- The reachability gate (S1) beats the walk test (S2): even a walked consumer's build-time keys stay out when bdeps is off. Portage `lib/_emerge/depgraph.py:4194-4247`: DEPEND/BDEPEND read only with `with_bdeps` (Portage empties them otherwise); RDEPEND/PDEPEND/IDEPEND stay unconditional.

## fn slot_operator_rebuild_scan_reinstall_parent_and_skip_clauses
- Backlog #161 S1: the `Upgrade | Downgrade | Reinstall` arm.

## fn slot_operator_rebuild_scan_newslot_arm_fires_without_a_scheduled_provider
- Backlog #269: the `mmprov`/`mmcons` shape from the #253 recipe with only `mmcons` requested -- installed `mmprov-1` (`0/1`) + `mmprov-2` (`1/1`) + `mmcons-1` bound `mmprov:0/1=`, tree `mmprov-3` (`1/2`).
- Portage 3.0.82.2 container probe 2026-10-01 (`emerge --ignore-default-opts --pretend --color=n --backtrack=20 --update --deep app-misc/mmcons dev-libs/slotconflictoldconsumer dev-libs/slotconflictnewconsumer`): merges `mmprov-3` bare plus the `mmcons-1` rebuild (`rR`) with no `causing rebuilds` block. The update probe (`_slot_operator_update_probe` with `new_child_slot=True`, depgraph.py:3121-3126) finds `mmprov-3` among the available packages (`_iter_similar_available`) though no pass scheduled it; the backtrack (`_slot_operator_update_backtrack`, depgraph.py:2442) records the consumer alone. The pre-#269 scan ranged only over the scheduled `New`/`Upgrade` entries, so with no provider entry it scheduled nothing.
- The #252 shape (provider requested too): `want_update` rides on `--update`, and the greedy pin keeps it probing nothing.

## fn stale_pin_stale_bound_consumer_rebuilds_with_one_entry_per_slot

- Backlog #738 as a plan-level pin: the host `pvuDN @world` shape after
  #741/#744. `w738prov` is installed at sub-slot 3 with 4 visible;
  `w738cons` is installed bound to `w738prov:0/3=` while its tree ebuild
  carries the unversioned `w738prov:=`; a binary of the consumer built
  against `0/3=` sits in the pool. A `--update --deep --usepkg` request
  for the provider must settle with no slot conflict, one merge-bound
  entry per `(category, package, slot)`, the provider upgraded 3 -> 4,
  and the consumer rebuilt (charter property 1: the stale binding
  repairs instead of conflicting). The consumer stays outside the walk
  here, so the #741 stale-pin arm files the schedule: the `abi_rebuilds`
  pair and the `slot_operator_rebuild` row marker pin that path, unlike
  the in-walk repair a world-member consumer takes. The stale pool
  binary bakes `w738prov:0/3=`, which the update probe (`_slot_operator_update_backtrack`)
  masks in the same step because the provider moves to `0/4`; the
  source ebuild, which binds `:=`, then supplies the rebuild. The
  scan-level scheduling is pinned by
  `slot_operator_rebuild_scan_schedules_an_outside_consumer_whose_provider_moves_without_deep`
  and its deep siblings; this pins the assembled plan.

## fn slot_operator_rebuild_scan_schedules_an_outside_consumer_whose_provider_moves_without_deep

- The #744 shape without `--deep`: a consumer outside the walk whose
  provider the plan moves is rebuilt.

## fn rebuild_if_394_vdb
- Backlog numbers removed from the comment (original text): ---- `--rebuild-if-*` restart scan (backlog #394): over the reached set (merges and kept-installed nodes) name the installed parents whose walked buildtime edge lands on a dep this run merges. Portage records those edges in `_rebuild_config.add` and restarts the walk with the parents force-reinstalled (`depgraph.py:424-442`, `:531-576`, `:5692-5698`, outer loop `:12235`); the re-walk prints the `rR` row (oracle `LLM/evidence/2026-10-19-394/out/portage-a-unbuilt-deep.txt`: `U rebuildtrigger-2.0 [1.0]` + `rR rebuildconsumer-1.0` + `N r394top-1`, backtrack 1/20). ----
- Backlog numbers removed from the comment (original text): vdb with installed `rebuildtrigger-1.0` + `rebuildconsumer-1.0` (the `#394` oracle shape; the consumer's walked edge lives on its entry's `deps`, like the walk records it).

## fn rebuild_if_restart_names_a_reached_parent_behind_a_merged_build_dep
- Backlog numbers removed from the comment (original text): The #394 oracle shape: the trigger upgrades, the consumer is kept but walked with a buildtime edge to it. Portage restarts and prints the consumer `rR`.

## fn slot_operator_rebuild_scan_schedules_a_walked_installed_consumer_outside_reachable
- Backlog numbers removed from the comment (original text): An installed consumer the `--deep` walk recursed into is scheduled by the same-slot arm even when it is outside the reachable scope (#598); the same consumer unwalked is not. Portage: depgraph.py, _add_pkg (recurse under --deep)

## fn slot_operator_rebuild_scan_pairs_a_consumer_upgrading_in_the_same_run
- Backlog numbers removed from the comment (original text): #601: an installed consumer that is **upgrading in the same run** still contributes the `(provider, consumer)` display pair Portage lists under "causing rebuilds". Portage's `_compute_abi_rebuild_info` walks `_slot_operator_deps` and accepts a merge-bound replacement of the installed parent, upgrade or rebuild (`depgraph.py:1076-1090`); the cell has 48 rows where portuale has 34 because the scan's `in_graph && !already` skip (`rebuild_scan.rs:158`) drops every merge-bound consumer. Portage: depgraph.py, _compute_abi_rebuild_info
