# crates/portage-repo/src/resolve/feedback/missing_dep_similar.rs
Other candidates for a slot whose dependencies fail on the same package.

## fn missing_dep_similar_parents
- Portage `depgraph.py::_missing_dep_similar_parents`: when a dependency cannot be satisfied, other packages matching the parent's slot atom (ebuilds, binary packages and the installed instance, any version) whose selected dependency atoms name the same `cat/pkg` with no selectable package are masked in the same backtracking step. The candidate pool is filtered by the parent's slot and already-masked entries, without `_iter_similar_available`'s visibility/`--exclude` checks. `package_masked` mirrors Portage's `pkg in _runtime_pkg_mask` keyed by package object: a plain `!=cpv` mask hides the ebuild only, a `[binary:id]` mask hides that binary build, and an `[installed]` mask hides the installed instance.
- Each sibling's metadata is read through `reduced_dep_tree` with its enabled USE and `collect_selected_atoms` selects `||` arms using current availability, approximating `_select_atoms`. An atom for the same cp that parses as a non-blocker and has no selectable package under the grown masks yields one mask entry with reason `MissingDependency`; the original parent (`neg == parent_neg`) is skipped.
- `atom_satisfiable` checks the tree ebuilds via `atom_currently_satisfiable`, installed instances, and local/remote binary candidates against the grown masks, while honoring instance-only mask markers.

## fn parent_slot_for
- Derives the parent slot from the pass entry matching the version in `parent_neg` (the neg carries `[installed]`/`[binary:*]` kind markers), falling back to installed candidates and repo metadata.

## fn collect_selected_atoms
- Walks a reduced dependency tree; for an any-of group it selects the first arm whose atoms are **all** satisfiable and otherwise falls back to the first arm, matching `_select_atoms`'s choice for a sibling that cannot be selected.
- Backlog #1229: the arm test used `any` instead of `all`, so `|| ( ( x missing ) y )` selected `( x missing )` because `x` existed; the sibling's `missing` then made `_missing_dep_similar_parents` mask the valid older parent too and resolution failed (`g4_similar`). Portage's `_select_atoms` only picks an arm when the conjunction is satisfiable.
