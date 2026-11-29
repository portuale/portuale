# crates/sestante/src/applets/qsize.rs
`qsize` (#857, S1): file counts and size of installed packages, measured on disk.

## fn measure (#857)
- Source read: portage-utils 0.97.1 `qsize.c` (behaviour only). Every `obj` and `sym` line of `CONTENTS` is a **file**, even one that cannot be read or is missing; everything else (`dir`, `dev`, `fif`) is a non-file. The size is `lstat` size, or blocks times 512 with `-f`, added once per inode: the set of `(dev, ino)` is **one for the whole run**, so a hard link between two packages counts once, and `N files (M unique)` appears when `M` differs from `N`.
- Byte-identical to the host's `qsize` on every second installed package, with default units, `-b -f`, `-k -s` and `-i man` (2026-11-29), after sorting and dropping two artefacts of the original that are not copied: a trailing space on the default-unit line and a leading space before `Totals`.
- `qsize NAME` takes atoms, so a bare name is exact (not a substring as in `qlist`); with no argument every installed package is listed.
- Sizes: under 1 KiB the bare number of bytes; from 1 KiB `598.1K`, `22.8M` with one decimal, halves rounding up (748.25 gives `748.3`); `-k`/`-m` round to the nearest whole `KiB`/`MiB`; `-b` gives `N bytes`. `-i REGEXP` uses the `regex` crate (the original: POSIX extended); the ignored names are counted as `names-ignored`.
- Not yet: `-F`.
