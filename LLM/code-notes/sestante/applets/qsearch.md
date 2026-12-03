# crates/sestante/src/applets/qsearch.rs
`qsearch` over the repositories (#858). The newest version of each package (per repository) is the one shown, its `DESCRIPTION` or, with `-H`, its `HOMEPAGE`.

## fn run
- The regex is positional (the host's help says `-S <arg>` but its source takes no value). `-s` names, `-S` descriptions, both together is "either"; default is names only. Regex is case-insensitive.
- Compared with the host's `qsearch` on 2026-11-29 with `-s`, `-S`, `-sS`, `-H`, `-a`, `-N`, `-v`, `-R`, `-F`: identical except for packages of the overlay `buildovl` the host ignores (sestante reads all of `repos.conf`).
- Deliberate differences: output is sorted by package then repository (the host goes repository by repository); exit 1 when nothing matched (host: 0). `%[REPO]` in `-F` is the bare repository name, the default `-R` format adds `::`.

## `-V`/`--version` (#882)
- Answered with the sestante banner: `<applet> (sestante) <version>` on stdout, exit 0, stderr empty. The wording follows the convention `etc-update`, `dispatch-conf` and `eix` already use (`src/applets/etc_update.rs:59-61`, `src/applets/dispatch_conf.rs:156-162`, `src/applets/eix.rs:191-193`); the shared half is `args::write_version`, called after `-h` and before the unknown-option scan.
- Deliberate difference: portage-utils 0.97.1 prints its own `portage-utils-0.97.1` banner instead (`src/applets.h:150`, `src/main.c:180-204`, host probes 2026-12-03). sestante names itself and its own version rather than impersonating the original. Grounding and pinned rows: `qlist.md` `## -V/--version (all q* applets, #882)` and `crates/sestante/tests/q_version.rs`.
