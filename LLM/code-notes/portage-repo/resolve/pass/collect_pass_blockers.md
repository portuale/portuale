# crates/portage-repo/src/resolve/pass/collect_pass_blockers.rs
Collect the pass blockers and flag tree-solved replacements.

## fn collect_pass_blockers
- Backlog #77 (A1): Portage `depgraph.py:8919-9078`, early exit at `:8908-8910`.
- Backlog #81: everything but `--tree` display ignores the flags.


## gate threading (#571)
- `CollectUnwalkedInstalledBlockersArgs` uses `ctx.gate()`.

## fn running_root_conflicts
- #1187: each pending blocker carries `running` (from `dep_running_tags`; a token in both halves gives two). Before, a blocker of a host tool was matched against the target root: a host with the blocked package got both, and a target with it was refused for nothing.
- The installed packages of the running root are not scanned for blockers of their own against a new tool; only the plan's blockers are checked there.
- Decision: no removal is planned on the running root for a build into another root, weak or strong. Portage would unmerge for a weak one. The run is refused and names the package, so the user decides (charter property 4).
