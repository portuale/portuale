# crates/sestante/src/applets/qatom.rs
`qatom` (#857, S0): splits atoms, needs no database.

## fn value (#857)
- `%{X}` prints `<unset>` for a missing part, `%[X]` prints nothing. `%{PR}` is `r0` when the version has no revision (PMS: PR is `r0` then), `%[PR]` only a written revision; the default format therefore prints `3.12.1` followed by an empty column. Host `qatom` 2026-11-29 behaves the same, and all five probe atoms are byte-identical in the default format and with `-p`.
- Not copied: `qatom 'cat/@@bad'` prints `cat @@bad <unset>` and exits 0 on the host. Here an atom with characters outside the PMS sets is an error, exit 2.
- Not yet: `-c`, `-s` (compare) and `-l` (lookup in the tree).
