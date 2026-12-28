# crates/portuale/src/pretend/blocker_parents.rs

## struct BlockerParents
- Portage's per-package list of `_show_unsatisfied_blockers` (depgraph.py:11616-11716), printed between the error and the handbook link, also under `--quiet` (backlog #1253).
- Kept different on purpose (charter property 5): a package the plan would have to remove says what keeps it (`required by @selected`, installed dependents), where Portage only names it when the graph reached it; packages needed only by the other conflicting package are not pruned; no `USE=` of the parents.
- An installed dependent whose package the plan replaces is left out: its recorded dependencies are about to change.

## fn needed_by / kept_by
2026-12-28 (opencode review 005): a `||` arm the plan left aside is no reason for a package, and only a package the plan merges replaces its installed copy.
