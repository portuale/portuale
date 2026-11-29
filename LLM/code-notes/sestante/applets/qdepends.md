# crates/sestante/src/applets/qdepends.rs
`qdepends` on the installed-package database (#857, S2). Dependency strings come from the VDB files `DEPEND`, `RDEPEND`, `PDEPEND`, `BDEPEND`, `IDEPEND`, parsed by `deps.rs`.

## fn search (#857)
- Forward: the packages the arguments name exactly (the original compares atoms, so no substring), one line `cat/pf: atom atom ...`. With no `-d -r -p -b -I` all five types count.
- `-Q` (reverse): every installed package is looked at; it is shown when one of its atoms names an argument (`deps::names`: a bare name matches every version of the dependency, an argument with an operator needs the same operator and version). `-q` lists only the atoms that hit, `-qq` only the label.
- `-v` prints each type as `NAME="` + tree indented four spaces + `"`, groups and USE conditionals kept. `-S` prints the same for strings given on the command line.
- Decisions: atoms appear in the order written, each once (the original prints them in an unspecified, reversed set order); `-q` really shortens the output (the original's `-q` never changed the label, source read). The host also rewrites a stored `(-)` USE default to `(+)` when it prints; sestante prints what the VDB holds.
- Compared with the host's `qdepends` on 2026-11-29: same words for forward and reverse queries, same `-v`, `-S`, `-Qqq`, exit codes.
- `-t`, `-U`, `-R` need the repository tree or the profile (#858 and #860) and answer "not implemented yet", exit 2.
