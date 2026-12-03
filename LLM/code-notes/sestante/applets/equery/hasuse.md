# crates/sestante/src/applets/equery/hasuse.rs
gentoolkit 0.8.2 `equery hasuse`: installed packages whose `IUSE` has a flag.
## fn run
- A package hits when its `IUSE` has the exact flag, after stripping the `+`/`-` default marker. Rows come from `list::row`; exit 1 when no flag matched any package.
- `-I -o -p` (and their long forms) need the tree: refused, exit 2. The original ignores the long `--exclude-installed` because of a typo in its parser; here it is simply refused.
- `-i/--installed` is accepted and ignored (a legacy no-op in the original's opts).
- Heading keeps the original's trailing space: ` * Searching for USE flag nls ... `.

## Intentional differences from gentoolkit 0.8.2
- Location and mask columns as in `list.md`; several flags are separated by a blank line only in the verbose form.

## JSON
- Rows are `list::row` objects; the heading and the blank line between flags are text-only (`Eq::verbose`), so `-N --json` gives pure rows. `--json` is sestante's own mode; gentoolkit 0.8.2 `equery/hasuse.py:133-135` has no `--json`.
