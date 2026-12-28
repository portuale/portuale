# crates/portage-repo/src/resolve/pass/initial_outcome.rs
The initial outcome for one queued atom: complete-mode pin, sibling collapse, resolve.

## fn resolve_initial_outcome
- Portage `_complete_graph`'s `_select_pkg_from_graph` (`depgraph.py:8495`): in complete mode the deep re-walk of the required sets may only pick a package already in the graph or installed -- never resolve/merge anything new. For a dependency atom whose `cp` isn't a genuine phase-1 merge target, that means an installed version that satisfies it -> `AlreadyInstalled` (deep-walk its deps, merge nothing); nothing installed -> Portage's `_initially_unsatisfied_deps`, no graph node -> drop. Done before `resolve_pretend`, not after; top-level atoms always go through `resolve_pretend` (their `NoVisibleCandidate` is fatal, handled below).
- Portage `_initially_unsatisfied_deps` for the nothing-installed drop. Resolving every installed package fully made `emerge -pt gnome-control-center` take minutes; only the CLI layer's complete pass populates `complete_locked_merges`.
- Backlog #236 (B): Portage `_minimize_children` (`_emerge/depgraph.py:4751-4854`) is called on every parent's selected atom set (`:4521`/`:4660`). Portage selects a package for each of the parent's atoms first, then -- per cp with two or more distinct selections -- eliminates the redundant ones, installed first and ascending, so an atom whose own pick is also satisfied by another selection is re-pointed at that one. Portuale resolves each queued atom on its own, so the collapse point is built here: the first sibling popped resolves the whole group and pins every member's outcome. Backlog #1238: Portage's `_minimize_children` also runs on the selected atoms of a popped disjunction bundle (`_wrapped_add_pkg_dep_string` calls `_add_pkg_dep_string` on the chosen atoms of `_select_atoms`), so `|| ( b ) || ( b:1 )` collapses both chosen atoms onto `b-1` instead of installing `b-2` and `b-1`; the group now accepts `||`-chosen siblings (same owner, depth, root and `from_disjunction` phase, never mixed with plain siblings). Dominant shape is an installed parent's dynamic deps (`FakeVartree._apply_dynamic_deps`): the live `cat/pkg:=` picks the tree's highest while the appended built `>=cat/pkg-1.0:0/1=` picks the installed one, and Portage binds both to the installed instance (the #211 update probe decides upgrades afterwards). The owner's plain siblings are contiguous at the queue front because one `enqueue_*` call pushed them together.


## fn resolve_initial_outcome (#394 locked-merge reuse)
- Backlog #394: in complete mode a locked merge keeps its phase-1 node instead of re-resolving from installed (which never wants an update -- `want_update = !complete_mode` -- and would demote it to kept). The pick is verified against the pulling atom (`match_from_list` on `cpv:slot/sub`) and the pass constraints (`satisfies_extra_constraints`) first; a masked or conflicting pick falls through. Top-level atoms always resolve. Portage: `_complete_graph` (`depgraph.py:8661`, `_select_pkg_from_graph`).
- Only `New`/`Upgrade`/`Downgrade` picks ever enter the map (see `ResolveRequest::complete_reuse`); `Reinstall` outcomes always take the normal path, so the reinstall machinery (slot-op scan + eliminate, restart step, flips) runs identically in both phases.

## gate threading (#571)
- `cp_has_tree_or_binary_candidate` and the `minimize_children` site use `ctx.gate()`.

## minimize_children prediction (#1089)

The prediction that settles same-cp sibling atoms as `AlreadyInstalled` skips an atom for which `installed_hidden_by_package_mask` holds; otherwise the masked installed provider stayed in the plan and its holders were not rebuilt.

## minimize group and resolving root (backlog #1047)
- The `_minimize_children` group holds only items of the popped item's own root, and a pin is keyed by owner, atom and root: a target-root pick (`New`) must not answer for a running-root atom that an installed package satisfies.

## fn resolve_initial_outcome (#1457, locked merges)
The complete walk may only use what the first walk merged or what is installed, and dropped any other dependency without a word. That is right for a package that stays (its unmet dependency is not new), but the walk may itself decide a rebuild the first walk did not have: `emerge -u @world` rebuilt a `:=` consumer without merging its missing `BDEPEND`. Now only the dependency of a package that is not merged is dropped.
