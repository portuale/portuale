# crates/sestante/src/applets/format.rs
The `-F` format strings (#857).

## fn value (#857)
`%{X}` prints the part or `<unset>`; `%[X]` prints the part or nothing. Since S2 the bracket form of `CATEGORY` ends in a slash (`%[CATEGORY]%[PN]` gives `sys-apps/sed`, and just `sed` when the atom has no category), as the host's `qatom -F` and `qdepends -F` do; the brace form has no slash. Found when `qdepends -F '%[CATEGORY]%[PN]'` printed `sys-appssed`.
