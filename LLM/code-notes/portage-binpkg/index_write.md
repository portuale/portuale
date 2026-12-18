# crates/portage-binpkg/src/index_write.rs
The writer for `<pkgdir>/Packages`, used by `sestante emaint binhost`. `portuale`'s own `--buildpkg`/`quickpkg` writer (`ebuild_package.rs`, `write_packages_index_entry`) is a different path: it edits one stanza of an existing file under the Portage lock and takes its header from a resolved snapshot. This one writes the whole file from a scan.

## fn render_packages_index
- Header: the kept keys of the old header, then `PACKAGES` (entry count), `TIMESTAMP` (given) and `VERSION: 0`, all sorted by key. One blank line after each block, as Portage's `PackageIndex._writepkgindex`.
- Stanza: keys sorted by their internal name (`MTIME` sorts as `_mtime_`, `REPO` as `repository`, the same rule as `sort_stanza_fields_for_write` in `portuale`), empty values and the defaults `SLOT: 0` and `EAPI: 0` dropped (Portage `PackageIndex.write` drops values equal to `_pkgindex_default_pkg_data`). The scan's `_mtime_` and `repository` are written as `MTIME` and `REPO`. Entry order is the order given; `populate_local_pkgdir` sorts by `CPV`. Same input, same bytes; only the timestamp varies between runs.
- No `Packages.gz` is written; the caller says so.

## fn same_stanzas
Order-independent comparison of two entry lists after the same normalisation as the writer. This is how `binhost` decides the index is current: comparing text would flag a Portage-written file whose key order or defaults differ.

## fn fill_missing_index_digests
Adds all four `PKGINDEX_HASHES` fields to every stanza whose `SHA512` is absent or empty, hashing the file named by its `PATH`. Matches Portage 3.0.84's `BinhostHandler._need_update` staleness trigger and `_pkgindex_entry`'s fresh digests on `emaint binhost --fix`; stanzas that already carry `SHA512` are left untouched.
