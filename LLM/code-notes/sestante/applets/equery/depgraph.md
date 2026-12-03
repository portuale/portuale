# crates/sestante/src/applets/equery/depgraph.rs
gentoolkit 0.8.2 `equery depgraph`: the dependency tree of the matching tree packages, without USE evaluation.
## fn run
- Every ebuild matching the query gets a graph. Dependencies are read from the cache in the order DEPEND, RDEPEND, BDEPEND, PDEPEND, IDEPEND; blockers are dropped; `||` and USE conditions are not evaluated (all branches are walked), as the original does.
- An atom is resolved to the highest visible ebuild matching it, else the highest one; an atom with no ebuild is skipped. Depth first, every ebuild once (the first time it is reached), an atom string resolved once. `--depth=N` (default 1, 0 = no limit).
- Row: indent, `` `-- ``, cpv, ` (atom)` without slot and USE deps, the keyword word or `M[package.mask]` / `M[~arch keyword]` / `M[missing keyword]`, ` [use deps]`. `-l` replaces the tree by `[  n]` counters, `-A -M -U` drop the three columns. Quiet: `cpv:` and bare linear rows.

## Intentional differences from gentoolkit 0.8.2
- The keyword shown is the tree ebuild's; the original reads the installed copy's `KEYWORDS` when there is one.
- The blank line before each graph is written in order; the original's reaches a pipe late.
- The heading names the query as written.

## JSON rows
- `--json` is sestante's own mode: gentoolkit 0.8.2 `equery/depgraph.py:199-200` has no `--json`. One object per node, root and children: `query`, `depth`, `cpv`, `atom`, `mask`, `use_flags`.
- Only `-A`/`-M`/`-U` null a field. Quiet does not, because quiet is a text-layout rule, so `-q --json` keeps the same fields.
- `atom` is the cleaned atom the text column prints (`shown`); `use_flags` is the atom's `[...]` dependency tokens as an array; the root has `atom` and `use_flags` null.
- `-l` adds no field: it only swaps the text tree for `[ n]` counters, and every object already carries `depth`.
- No heading, blank line or stats line is written in JSON.
