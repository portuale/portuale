# crates/sestante/src/applets/eix_update.rs
`eix-update`: writes the eix index from the repositories' md5-cache.

## fn build
One version per ebuild. An ebuild without a cache entry, or whose entry's `_md5_` no longer matches the ebuild file, is sourced (see `eixsource.rs`); if that fails it is listed with what the cache says, or empty. Package description, homepage and license are those of the newest version. The main repository is overlay 0 (`is_main`, else the first one in `repos.conf` order).

Mask bits, compared with `eix-update` on the real tree with a clean config: bit 1 for an atom of any repository's `profiles/package.mask` or of the profile chain's `package.mask` files (a `-atom` line removes an earlier one across the whole chain, which matters: the chain unmasks `dev-libs/libaio`); bit 4 (system) for versions matching a `*atom` of a profile `packages` file, bit 2 ("profile") for the other versions of a package that has such atoms (this is why old bash slots show `[P]`). User `/etc/portage/package.*` is not read. The XML of both databases agrees byte for byte.

## fn update
Writes next to the target and renames. Output is silent with `-q`, else one line "Wrote N packages to FILE".

## Deliberate differences
The original's other cache methods, `-x`/`-m`/`-a` and the rest of its options; here those answer "not implemented yet". `-o FILE` is the only way to name another file (the original also has `--output`, same here).

## Sourcing (eixsource.rs)
Compared with `eix-update` on the real tree (host eix 0.36.9, repositories `gentoo` and `buildovl`, `eix --xml` of both databases): identical except `dev-build/bazel-3.7.2-r1`, whose `java-pkg-2` eclass dies for EAPI 7; eix sources it anyway, portuale's depend phase fails, so it is listed empty with a warning. The stale-entry rule is eix's own: only the ebuild file's md5 against `_md5_` (not the eclasses, unlike Portage's validity check, which flagged many fresh entries as stale); an entry without `_md5_` is trusted, which hand-made test fixtures rely on.

Mechanism: no sourcing code lives in sestante. The `portuale` binary (`$PORTUALE`, else beside the running executable or one directory up, else `PATH`) runs `emerge --regen` against a scratch config root under `$TMPDIR/sestante-eix-<pid>-<n>`: `etc/portage` entries linked from the real one except `repos.conf`; per repository a skeleton (`eclass` link, `profiles` as a directory of links plus a `categories` file naming the needed categories, `layout.conf` copy, a COPY of each ebuild to source; links would be resolved by the phase and find the real repository). The cache is written in the skeleton only, read back, and the scratch removed. The real repository is never written (an earlier attempt that symlinked package directories made the phase see the real repository; note `rm -rf` through such links deletes the real files). Cost on the real tree: 48 ebuilds in about one second.

Without a `portuale` binary the ebuilds are listed from the cache (or empty) with a warning on stderr.
