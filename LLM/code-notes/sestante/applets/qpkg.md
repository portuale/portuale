# crates/sestante/src/applets/qpkg.rs

## fn run
Read side of portage-utils `qpkg` only. `-c` and `-E` without `-p` now delete: only the file each listed package was found as, only a plain file or
symlink below the packages directory (a PATH leaving it is an error), and the `Packages` index is not
rewritten (the original does not either). `-p` prints "that would be freed" and removes nothing; `--json` rows of -c/-E
gain `removed`. Building packages (`qpkg atom` without `-p`) exits 2 "writes files: not implemented yet": it
needs a quickpkg-style tarball from the installed files, which stays out.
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
