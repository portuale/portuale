# crates/sestante/src/applets/equery/hasuse.rs
gentoolkit 0.8.2 `equery hasuse`: installed packages whose `IUSE` has a flag.
## fn run
- A package hits when its `IUSE` has the exact flag, after stripping the `+`/`-` default marker. Rows come from `list::row`; exit 1 when no flag matched any package.
- `-I -o -p` (and their long forms) search the tree: the candidates are `list_tree::candidates` (installed plus tree ebuilds), each probed in its `IUSE` — the installed field when the package is installed, else the ebuild's metadata. Rows print through `list_tree::describe`/`shown`; unlike `has`, a filtered row does not count (the original keys `got_match` off the display function), so a flag that only matches hidden rows exits 1. `-I` alone is an error, exit 1. The long `--exclude-installed` is accepted (the original ignores it through its `--exclue-installed` typo).
- `-i/--installed` is accepted and ignored (a legacy no-op in the original's opts).
- Heading keeps the original's trailing space: ` * Searching for USE flag nls ... `.

## Intentional differences from gentoolkit 0.8.2
- Location and mask columns as in `list.md`; several flags are separated by a blank line only in the verbose form.
- `-I` alone exits 1 with the original's "Not searching ..." sentence under the `equery hasuse:` prefix (the original prints a traceback).

## JSON
- Rows are `list::row` objects; the heading and the blank line between flags are text-only (`Eq::verbose`), so `-N --json` gives pure rows. `--json` is sestante's own mode; gentoolkit 0.8.2 `equery/hasuse.py:133-135` has no `--json`.
