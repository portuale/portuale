# crates/sestante/src/applets/qdepends.rs
`qdepends` on the installed-package database (#857, S2). Dependency strings come from the VDB files `DEPEND`, `RDEPEND`, `PDEPEND`, `BDEPEND`, `IDEPEND`, parsed by `deps.rs`.

## fn search (#857)
- Forward: the packages the arguments name exactly (the original compares atoms, so no substring), one line `cat/pf: atom atom ...`. With no `-d -r -p -b -I` all five types count.
- `-F` formats the label part with the shared `format::expand`. Since #921 a malformed format prints inline (`<BAD:VAR>`, a lone `%` dropped, an unterminated opener dropped) and exits 0, as `libq/atom.c atom_format_r` does (`format.md` `## fn expand`).
- `-Q` (reverse): every installed package is looked at; it is shown when one of its atoms names an argument (`deps::names`: a bare name matches every version of the dependency, an argument with an operator needs the same operator and version). `-q` lists only the atoms that hit, `-qq` only the label.
- `-v` prints each type as `NAME="` + tree indented four spaces + `"`, groups and USE conditionals kept. `-S` prints the same for strings given on the command line.
- Decisions: atoms appear in the order written, each once (the original prints them in an unspecified, reversed set order); `-q` really shortens the output (the original's `-q` never changed the label, source read). The host also rewrites a stored `(-)` USE default to `(+)` when it prints; sestante prints what the VDB holds.
- Compared with the host's `qdepends` on 2026-11-29: same words for forward and reverse queries, same `-v`, `-S`, `-Qqq`, exit codes.

## gap table -t -U -R (#879, slice qdepends)

| flag | original 0.97.1 | needs | verdict |
|---|---|---|---|
| `-t`/`--tree` | search ebuilds in the tree (`qdepends.c` `tree_open` + `tree_foreach_pkg_sorted`) | ebuild-tree search + per-ebuild dep strings | residue (#858/#860), still stub, exit 2 |
| `-U`/`--use` | `dep_prune_use(tree, ev_use)` (`libq/dep.c:336`); `ev_use` is the profile USE stack: make.globals, stacked profiles, make.conf, then `$USE` (`main.c` `initialize_portage_env`) | profile reader sestante does not have | residue (#858/#860), still stub, exit 2 |
| `-R`/`--resolve` | `dep_resolve_tree(tree, vdb)` before flattening, every mode except `-S` (`qdepends.c:192-194`) | installed VDB only | **implemented** |

## fn Pool::resolve (#879)

- Each atom resolves against the installed VDB: the latest installed match wins (`libq/dep.c:355` `TREE_MATCH_LATEST`), no match keeps the atom verbatim, blockers included. Matching reuses `portage_dep::match_from_list`, which like the original ignores USE deps (`gpg[ssl(+)]` resolves; probed on the host 2026-12-01).
- A stored slot resolves to `cpv:slot::repo` (`SLOT` + `repository` files), a bare atom to the bare cpv: `libq/tree.c` completes the match atom only when the query names a slot, probed (`:0` gained `:0::gentoo`, bare atoms did not).
- Display-only: reverse hits are still found on the VDB text, then resolved for printing, so `-R` never changes which packages match. Written order with dedup is kept (see `search`).
- Deliberate deviations from the 0.97.1 binary, all probed 2026-12-01: (1) a blocker resolves to the package it names (`!sys-apps/attr` to `sys-apps/attr-2.6.1`), not to whatever the VDB iteration leaves last — the binary's `atom_compare` fall-through lets a blocker match every package and the shared atom cache then leaks a completion from one atom into the next, both order-dependent; (2) `-U` with no explicit type selects all five types like `qdepends` without `-U`, while 0.97.1 prints nothing because `QMODE_FILTERUSE` is missing from its default-type condition (fixed upstream afterwards); (3) same written order as the non-`-R` listing instead of the binary's set order.
- `-S` ignores `-R` (the pretty path never searches), `-v` resolves in place with groups kept, `--json` resolves its arrays the same way (sestante-only output, so only consistency with the text listing is promised).

## `-V`/`--version` (#882)
- Answered with the sestante banner: `<applet> (sestante) <version>` on stdout, exit 0, stderr empty. The wording follows the convention `etc-update`, `dispatch-conf` and `eix` already use (`src/applets/etc_update.rs:59-61`, `src/applets/dispatch_conf.rs:156-162`, `src/applets/eix.rs:191-193`); the shared half is `args::write_version`, called after `-h` and before the unknown-option scan.
- Deliberate difference: portage-utils 0.97.1 prints its own `portage-utils-0.97.1` banner instead (`src/applets.h:150`, `src/main.c:180-204`, host probes 2026-12-03). sestante names itself and its own version rather than impersonating the original. Grounding and pinned rows: `qlist.md` `## -V/--version (all q* applets, #882)` and `crates/sestante/tests/q_version.rs`.
