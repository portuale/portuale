# crates/sestante/src/applets/quse.rs
`quse -I` (#857, S1): installed packages whose `IUSE` has a flag.

## fn search (#857)
- Prints `cat/pn: <the whole IUSE>`; the flag is compared without its `+`/`-` default marker. `-e` exact, otherwise a **substring** (the original: a regular expression; same decision as `qlist`, owner 2026-11-29). `-p ATOM` restricts to the packages that atom names, exactly (source read: the original also uses an atom there). `-R` appends `::repo`, `-v` uses `cat/pf`.
- Byte-identical to the host's `quse -I` for `-e readline`, `-v`, `-R`, `-p sys-apps`, `-p sys-apps/sed`, an unknown flag (2026-11-29).
- Without `-I` the original searches the tree's ebuilds, and `-a -L -D` read profile descriptions; those need the repository layer (#858) and answer "not implemented yet", exit 2.
