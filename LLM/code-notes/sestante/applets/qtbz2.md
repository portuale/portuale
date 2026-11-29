# crates/sestante/src/applets/qtbz2.rs

## fn run
Read side of portage-utils `qtbz2`: split a `.tbz2` into `tar.bz2` and xpak
(`-s`, `-t` tar only, `-x` xpak only, `-d DIR`, `-O` to stdout, names as in
the original: derived from the input, or given as arguments 2 and 3).

Deliberate differences:
- `-j` (join), and any `.tar.bz2` input that would autodetect to join, is
  refused with exit 2, "writes files: not implemented yet".
- Derived output names must be one plain file name; a name the user types
  is theirs, as in the original.
- Failures (invalid tbz2, unwritable output) exit 2 with a message; the
  original warns and still exits 0.
- `-v` prints exact byte sizes, not the human-readable form.
- gpkg is not accepted: a gpkg has no tar.bz2/xpak halves.

## fn split
Layout: `tar.bz2 | xpak | be32(xpak length) | "STOP"`.
