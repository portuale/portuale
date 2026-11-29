# crates/sestante/src/applets/treekw.rs
Shared pieces of the tree applets about keywords (#858): `qkeyword`, `eshowkw`, `equery keywords`, `imlate`, `epkginfo`.

## fn arch_list
- Architectures from every repository's `profiles/arch.list`, plain names first, prefix ones (`x64-macos`) after, ordered by what follows the first dash, like `qkeyword`. A tree without `arch.list` falls back to the names its `KEYWORDS` use, so a small test tree needs no extra file.

## fn table_arches
- The `eshowkw` column order, read from gentoolkit's sort key (source read, not copied): prefix last, stable-keyword architectures (`profiles/arches.desc`) before testing ones, then architectures whose best profile in `profiles.desc` is not `exp`, then by name. This is why `m68k` is last on the host.

## fn system_arch
- `ARCH` of the profile chain (`make.profile` and its relative `parent` lines, parents first) then `make.conf`; last one wins. `repo:path` parents are skipped (they need the repository list); the architecture profile is reached through relative ones on a real system.

## fn names
- Plain `cat/pn` or `pn` is an exact match (not a substring, unlike the installed-package applets); operators and `*` globs follow the PMS through `portage_dep`.

## fn masked_by
- Only the repositories' `profiles/package.mask`; the user's `package.mask` and the profile mask are not read (needs the profile crate).
