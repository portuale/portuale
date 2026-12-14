# #1044 findings (lane B1)

Reproducer: stage3 seed chroot, `ROOT=/tmp/stage1root emerge -pv <list.txt>` (the stage1 list). Portage: 96 packages, rc 0. portuale before: `Error: circular dependencies` (autoconf -> perl -> virtual/libcrypt (buildtime_slot_op) -> libxcrypt -> glibc -> python -> autoconf).

## Root cause (in the resolver, not the VDB read)

Portage `depgraph.py` `_add_pkg_deps` (about 4225-4300): `depend_root = ESYSROOT` (SYSROOT `/`) for `DEPEND`, `BDEPEND` and `IDEPEND` against the running root. Its digraph (`portage-debug.out`) shows the build-time edges of every package merged into `/tmp/stage1root` pointing at the packages installed in `/`; only runtime edges reach the scheduled nodes.

portuale already walks those atoms against the running root (`dep_running_tags`, `edge_kind_map` is root-qualified and soft because the running root satisfies them). The cycle came from the second reading, the `deps` edges in `resolve/cycles.rs`: the slot-op arm of `find_hard_cycles` and the buildtime arm of `find_restart_cycles` asked `dep_edge_satisfied_by_installed(root, ..)` with the TARGET root (empty VDB), so every such edge was "unsatisfied", and `dep_child_lookup` found no running-root instance and fell back to the cp-level index, i.e. the target-root node. Debug print confirmed: the only `hard` edges from the map were the `slotop` ones (`perl -> virtual/libcrypt`); the rest of the loop came from the restart-cycle deps arm.

## Fix

`edge_check_root` in `cycles.rs`: for a cross-root run the running root answers the satisfaction question for keys DEPEND/BDEPEND/IDEPEND (`dep_child_root`). `find_hard_cycles` (arg `running_root`) and `find_restart_cycles` take `ctx.cross_root()`.

## Result in the chroot

portuale after: 94 packages, rc 0. Portage: 96, rc 0. Difference (`after-pu.list` vs `after-pg.list`): portuale lacks `app-alternatives/gzip-1` and `app-alternatives/yacc-1-r2` (both 0 KiB; PDEPEND of app-arch/gzip and sys-devel/bison). Cause: `PassState::visited_atoms` is text-keyed, so the running-root `BDEPEND app-alternatives/gzip` (automake) hides the target-root `PDEPEND` of the same text. A per-root visited set gets the 96 but also prints a stray running-root `[ebuild  N] dev-build/autoconf-2.73-r2:2.73::gentoo` row (installed in `/`, should be AlreadyInstalled); not chased. Filed as residue, not part of the cycle fix.
