# crates/portage-repo/src/slot_operator/built_parent_update_probe.rs
The update probe for a merge-bound binary parent.

## fn child_has_slot_update
- Backlog #491 (Task 6): same-version tree candidates are skipped — a sub-slot move without a revbump is insignificant until a parent's rebuild needs it (then the slot-conflict probe takes over). Shared with the installed-parent probe; no existing caller behaviour changes (their trees carry no same-version candidates).

## fn other_consumers_accept
- Backlog #491 [A]. Portage `_slot_operator_update_probe` only accepts a replacement child when `_slot_operator_check_reverse_dependencies(dep.child, pkg, replacement_parent)` (`depgraph.py:2472`) passes: every other graph parent of the child must still match the new child, with built `:slot/sub=` atoms reduced to `:=`.
- Exemptions in Portage that this port mirrors: the replaced parent itself; a parent that is itself being replaced in the graph; a parent with a visible upgrade (`_upgrade_available`); a parent with a direct digraph edge to the child (`digraph.has_edge(parent, existing_pkg)`, `:2523`). Not mirrored: `_in_blocker_conflict` and `_too_deep`.
- The edge exemption decides `@world` versus a narrow request. In `@world` the installed `weston-16.0.0` is a root with an edge to `libdisplay-info`, so `<libdisplay-info-0.4.0:=` is exempt and the binary `mesa` is masked (Portage P1). In `emerge -uDpvN =kde-frameworks/kdbusaddons-6.31.0` `weston` only enters through the complete graph without an edge, so it refuses 0.4.0 and Portage masks nothing. Portuale approximates "has an edge" by `request_walk_consumers` (installed closure of the request atoms, not through replaced packages) and "is in the graph" by the live consumer set (the blocker-retry closure on a plain pass).
- Portage runs the probe after `_complete_graph`; portuale's first pass is plain, hence the blocker-retry stand-in.
- Portage 3.0.84 bug 984929: a failed atom is not a veto when the parent's `||` group has another arm (`_atom_has_any_of_alternative`, see `abi_probe.md`). `other_consumers_accept` delegates to `InstalledReachability::atom_has_any_of_alternative`; the candidate is then left to normal backtracking. Unit pin: `built_parent_update_probe_keeps_a_consumer_with_an_or_alternative` (alternative arm keeps the update, all-arms control still refuses).

## gate threading (#571)
- `BuiltParentUpdateProbeArgs`, `ChildUpdateArgs`, `OtherConsumers` and `has_visible_upgrade` carry the gate.

## fn similar_built_masks (3.0.84 prompt 1014)
- Bug 960617: when a merge-bound binary parent is masked for a stale built
  slot-operator dependency, mask every other binary package for the same slot
  whose reduced dependencies contain the exact same built atom in the same
  step. A binary built against the new sub-slot has a different atom and stays
  selectable. `parent_replaces_installed` lets a binary replacing an installed
  package probe past a graph child that does not satisfy its built atom (the
  same graph child already satisfies it for the new build, which is skipped by
  `graph_child_matches`).

## fn built_parent_update_probe (backlog #1070 bug A)
- Reads the graphed binary's own build (`read_binary_metadata_any_instance` with `BinaryBuild::of_entry`), not the newest build of its version; the mask it files carries the build tag with the time (`binary_build_tag`).

## fn similar_built_masks (backlog #1070 bug A)
- Masks and compares with `binary_build_tag(BinaryBuild::of(&candidate))`, so a sibling is named by `BUILD_ID@BUILD_TIME`.

## fn built_parent_update_probe (backlog #1070 bug B)
- The "graph child already satisfies the built atom" skip looked only at the first merge-bound entry of the child. In a conflicted slot (the stale binary pulled the old child, another parent pulled the new one) that first entry could be the old instance the stale binary pulled, so the probe filed nothing and the conflict stayed. Now the skip needs every merge-bound entry of the child in the atom's slot to match; otherwise the update probe runs and the binary is masked in the same pass, whatever the entry order.
- Portage reaches the same mask through `_slot_conflict_backtrack_abi` (any built parent, binary or installed) and `_slot_operator_update_backtrack` (`slot_operator_mask_built`).
- Unit test: `built_parent_update_probe_masks_a_stale_binary_in_a_conflicted_slot` (both entry orders, plus the bound-instance-only control).
- On the host `@world` update (sdl2-image / libjxl) this did not change the result: the libjxl conflict there is shown by the final passes of runs whose backtracking was already spent (no probe runs), not by a missed filing.

## fn similar_built_masks (backlog #1070, binhost builds)
- Looked at the local `$PKGDIR` only. Under `--getbinpkg` the other builds of a stale binary live on the binhost, so each restart masked one build and the next restart took the next one (host `@world`: qcoro-0.13.0 builds 6, 5, 4, 3 and qtwebengine builds 5..2 each cost a restart, all bound to the same `dev-qt/qtdeclarative:6/6.12.1=`). Now the binhost candidates (`list_remote_binary_candidates`) join the local ones when `getbinpkg` is set (`SimilarBuilds`, `BuiltParentUpdateProbeArgs::getbinpkg`).
- Portage's similar-built masking goes through `_iter_similar_available`, which iterates every package database, the remote binhost included.
- Pin: pmtest `test_1070d_stale_binhost_builds_give_way_together.py` (three binhost builds bound to the old sub-slot; `--backtrack=2` must be enough, one build per restart needed four).
