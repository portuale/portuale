# crates/sestante/src/applets/qsearch.rs
`qsearch` over the repositories (#858). The newest version of each package (per repository) is the one shown, its `DESCRIPTION` or, with `-H`, its `HOMEPAGE`.

## fn run
- The regex is positional (the host's help says `-S <arg>` but its source takes no value). `-s` names, `-S` descriptions, both together is "either"; default is names only. Regex is case-insensitive.
- Compared with the host's `qsearch` on 2026-11-29 with `-s`, `-S`, `-sS`, `-H`, `-a`, `-N`, `-v`, `-R`, `-F`: identical except for packages of the overlay `buildovl` the host ignores (sestante reads all of `repos.conf`).
- Deliberate differences: output is sorted by package then repository (the host goes repository by repository); exit 1 when nothing matched (host: 0). `%[REPO]` in `-F` is the bare repository name, the default `-R` format adds `::`.
