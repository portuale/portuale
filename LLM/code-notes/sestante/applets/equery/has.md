# crates/sestante/src/applets/equery/has.rs
gentoolkit 0.8.2 `equery has`: installed packages whose recorded variable holds a word.
## fn run
- `has VAR WORD... [--package ATOM]`: installed packages whose recorded `VAR` has `WORD` as a whole word. `USE IUSE CFLAGS CXXFLAGS LDFLAGS` are compared without a leading `+`/`-` (so `CFLAGS O2` matches `-O2`, as in the original); other variables are split on white space. The variable is read as a metadata field, or else as the file of that name in the entry (`CFLAGS`, `CHOST`, ...).
- No word: `--package` prints the raw value of that one package. More than one package named is an error, exit 2 (the original crashes on its missing error class); no `--package` either gives exit 2.
- With words and `--package`, only that atom is searched.
- `-I -o -p` (and their long forms) search the tree: the candidates are `list_tree::candidates` (installed plus tree ebuilds), each probed in its metadata — the installed record when the package is installed, else the ebuild's. Rows print through `list_tree::describe`/`shown`; a word that matches but is filtered out still counts (the original's `display_pkg` return value is ignored), so exit is 0 with just a heading. `-I` alone is an error, exit 1. The long `--exclude-installed` is accepted (the original ignores it through its `--exclue-installed` typo).
- `-i/--installed` is accepted and ignored (the original keeps it in the opts as a legacy no-op). `-q` is the global option; the module itself does not take it.

## Intentional differences from gentoolkit 0.8.2
- Location and mask columns as in `list.md`.
- `-I` alone exits 1 with the original's "Not searching ..." sentence under the `equery has:` prefix (the original prints a traceback).
- `--package` with tree options filters the candidates; `--package` without a word stays installed-only (tree ebuilds have no recorded environment to print).

## JSON
- Rows are `list::row_with` objects (`location`, `mask`, `cpv`, `slot`, `repo`). Headings and blank separators are text-only (`Eq::verbose`), so `-N --json` gives pure rows.
- `--package` without a word is one object `{"var":...,"value":...}`, the value the same collapsed-whitespace string the text form prints. `--json` is sestante's own mode; gentoolkit 0.8.2 `equery/has.py:148-149` has no `--json`.
