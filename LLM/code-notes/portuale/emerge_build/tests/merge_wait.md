# crates/portuale/src/emerge_build/tests/merge_wait.rs
Merge-wait scope and cycle-edge pins.

## fn none_scope_selects_nothing
- Oracle: upstream `test_merge_wait_scope.py` (`testMergeWaitScope`).

## fn blocking_deps_ignores_post_edges_of_cyclic_owners
- Oracle: commit `3d677b7b2` (bug 452172).

## fn running_only_roots_exclude_target_system_packages_and_deep_children, fn running_only_roots_filter_toolchain_members_to_the_running_root
- Oracle: upstream `test_merge_wait_scope.py` (`testMergeWaitRoots`, commits `dcb8fa95b` + `09af75d2b`): only packages in roots running jobs can see are selected, and the deep closure stays within them; `--root-deps` does not make a target ROOT visible.
