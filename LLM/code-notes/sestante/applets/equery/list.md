# crates/sestante/src/applets/equery/list.rs
gentoolkit 0.8.2 `equery list`: installed packages matching a query, and the row printing shared with `has`/`hasuse`.
## fn run
- Installed packages only, read from the VDB. Row: `[I--] [  ] cpv:slot` (the slot is the raw `SLOT`, sub-slot included, as the original shows it); quiet form: `cpv`. The location is always `I--` and the mask column always two spaces: without the tree nothing else can be known.
- Refused with exit 2 ("needs the repository tree and is not implemented yet"): none left (`-b` landed 2026-12-03). `@sets` are refused too (they need the profile).
- `-b/--binpkgs-missing`: gentoolkit `list_.py:113-124` (`get_binpkgs_missing`) and `:189-194`: the query matches installed packages only (`-p`/`-o`/`-I` are overridden), then the packages whose cpv is not in `$PKGDIR` are kept. The filter runs after the query matched, so a query whose packages all have a binary package prints no rows and stays exit 0; a query matching no installed package is still exit 1. A missing `$PKGDIR` reads as an empty binary set (`binpkgs::read`), so every installed package is listed. The binary packages come from the shared `crate::binpkgs::{pkgdir, read}`.
- Accepted: `-d` (cps with more than one installed version, so two slots of one cp count), `-f` regex, `-F`, `-e -i --all --installed` (ignored). A bare name is exact (`query::select`).
- Query stops at the first query without a match (exit 1, error on stderr), like the original.

## fn expand
- `string.Template` rules: `$name`, `${name}`, `$$`; an unknown name stays literal. `$mask2` and `$keywords` are always empty (the tree has them), `$location` is `I--`, `$mask` is two spaces. `$revision` is empty when the version has none.

## Intentional differences from gentoolkit 0.8.2
- `[I--]` instead of `[IP-]`/`[I-O]`, `[  ]` instead of `[??]`/`[M ]`: no tree.
- Sorted output, deterministic; a no-match exit is 1 also in quiet mode (the original: 3).
- `-d` with nothing duplicated exits 1 (the original: 0, header only).
- The heading of an atom query names the atom as written (the original prints a name/category split).
- The error line is written after the heading, in stream order; the original's stderr line comes first only because of buffering.
- A blank line between queries only in the verbose form.

## fn list_tree::list (`-p -o -I -m`)
- The answer is the installed packages (unless `-I`) plus the tree's: `-p` adds the main repository's ebuilds, `-o` the other repositories'. Rows merge by cpv; the location is `I`, `P` (in the main repository), `O` (in another one) as found, for installed packages too. The mask column and `$keywords` come from `vis.rs`; an installed package without an ebuild shows `??`. `-m` prints the `package.mask` file and comment under a hard-masked row. `-I` alone is refused (nothing to search). `-d` ignores the tree options.
- The main repository is `main-repo` of `repos.conf`, else `gentoo`.

## fns Scope/candidates/describe/shown (shared with `has`/`hasuse`)
- `Scope::of` reads `-p/--portage-tree`, `-o/--overlay-tree`, `-I/--exclude-installed`; `empty` is `-I` without a tree, `tree` is any of the three.
- `candidates` merges installed `(Pkg, repo)` rows with the matching tree ebuilds into one `Entry` per cpv and sorts by category, name, version: an installed package is always kept; a tree ebuild nobody installed is listed only when its tree was asked for; `-I` also drops a tree ebuild whose cpv is installed. The main ebuild's metadata describes a package found in several repositories.
- `describe` gives the row's metadata, visibility and columns; installed-only entries show `I--`/`??`. `shown` is the original's location filter (`-p` alone keeps main rows, `-o` alone overlay rows, both keep everything).

## Intentional differences from gentoolkit 0.8.2 (tree options)
- `-o` marks `P` as well when the same cpv is also in the main repository; the original shows only `O` and lists such a package twice.
- Without the tree options the location stays `I--`: the tree is not read.

## JSON
- Rows are `row_with` objects (`location`, `mask`, `cpv`, `slot`, `repo`). Headings and blank separators are text-only (`Eq::verbose`), so `-N --json` gives one object per package. `--json` is sestante's own mode; gentoolkit 0.8.2 `equery/list_.py` has no `--json`.
