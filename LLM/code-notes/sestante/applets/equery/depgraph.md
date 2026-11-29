# crates/sestante/src/applets/equery/depgraph.rs

## fn run
- Every ebuild matching the query gets a graph. Dependencies are read from the cache in the order DEPEND, RDEPEND, BDEPEND, PDEPEND, IDEPEND; blockers are dropped; `||` and USE conditions are not evaluated (all branches are walked), as the original does.
- An atom is resolved to the highest visible ebuild matching it, else the highest one; an atom with no ebuild is skipped. Depth first, every ebuild once (the first time it is reached), an atom string resolved once. `--depth=N` (default 1, 0 = no limit).
- Row: indent, `` `-- ``, cpv, ` (atom)` without slot and USE deps, the keyword word or `M[package.mask]` / `M[~arch keyword]` / `M[missing keyword]`, ` [use deps]`. `-l` replaces the tree by `[  n]` counters, `-A -M -U` drop the three columns. Quiet: `cpv:` and bare linear rows.

## Intentional differences from gentoolkit 0.8.2
- The keyword shown is the tree ebuild's; the original reads the installed copy's `KEYWORDS` when there is one.
- The blank line before each graph is written in order; the original's reaches a pipe late.
- The heading names the query as written.
- `--json` is refused.
