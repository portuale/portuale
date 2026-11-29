# crates/sestante/src/applets/eix_update.rs
`eix-update`: writes the eix index from the repositories' md5-cache.

## fn build
One version per ebuild that has a cache entry; an ebuild without one is skipped (eix would source the ebuild; sestante never runs an ebuild). Package description, homepage and license are those of the newest version. The main repository is overlay 0 (`is_main`, else the first one in `repos.conf` order).

Mask bits, compared with `eix-update` on the real tree with a clean config: bit 1 for an atom of any repository's `profiles/package.mask` or of the profile chain's `package.mask` files (a `-atom` line removes an earlier one across the whole chain, which matters: the chain unmasks `dev-libs/libaio`); bit 4 (system) for versions matching a `*atom` of a profile `packages` file, bit 2 ("profile") for the other versions of a package that has such atoms (this is why old bash slots show `[P]`). User `/etc/portage/package.*` is not read. The XML of both databases agrees byte for byte.

## fn update
Writes next to the target and renames. Output is silent with `-q`, else one line "Wrote N packages to FILE".

## Deliberate differences
The original also reads ebuilds without cache through its `eix`/`ebuild` cache methods, other cache methods, `-x`/`-m`/`-a` and the rest of its options; here those answer "not implemented yet". `-o FILE` is the only way to name another file (the original also has `--output`, same here).
