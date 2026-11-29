# crates/sestante/src/applets/qpkg.rs

## fn run
Read side of portage-utils `qpkg` only. Forms that delete (`-c`, `-E` without
`-p`) or build packages (`qpkg atom` without `-p`) exit 2 with "removes files:"
or "writes files: not implemented yet"; owner allows writing tools later.
- `-c -p`: binpkgs whose `cat/pf` is not installed; `-E -p`: not in any
  repository; same ` [ N KiB ] cat/pf` rows and total line as the original.
- `-p atom`: ` - cat/pf:` for each installed match, as the original.

## fn binpkgs
Uses `portage_binpkg::populate_local_pkgdir` (the `Packages` index, then the
directory scan), so gpkg and xpak both work; the original only sees `.tbz2`
names. A missing SLOT is read as `0`.

## Deliberate differences
- `-l/--list [atom]` is an addition: plain list of binpkgs, `--json` rows.
- Atoms match by substring like the other applets (`pkgmatch::matches`).
- PKGDIR comes from make.conf via `profile_config`, below `--root`.
- On an empty `--root` the original prints nothing (no vdb); this lists all.
