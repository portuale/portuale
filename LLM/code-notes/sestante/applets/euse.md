# crates/sestante/src/applets/euse.rs

## fn run
Read-only forms: `-i`, `-I`, `-a`, with `-g`/`-l`. The editing forms `-E -D -R -P -p` are refused
with exit 2: sestante never edits make.conf or package.use. Exit 1 when nothing matched (the
original exits 0). Deliberate differences from gentoolkit's euse:
- global descriptions also come from `profiles/desc/*.desc` (as `<file>_<flag>`);
- `-I` does not prefix the description with the use.desc path (a grep side effect of the original);
- `-a` lists flags that are on, from every layer, USE_EXPAND flags included, and shows no
  package.use mentions;
- local descriptions are wrapped at 70 columns without trailing blanks;
- `-I -l` lists local flags of installed packages only, as the original.
Local version rows: `[A P B]` = result, package.use, ebuild IUSE default; a version whose IUSE does
not have the flag prints no brackets.
Column `G` is make.globals' `USE` (see the note of `Settings::load` in `useflags.rs`).
