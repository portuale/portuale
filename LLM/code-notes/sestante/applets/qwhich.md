# crates/sestante/src/applets/qwhich.rs
`qwhich -I` (#857, S1): the path of an installed entry.

## fn run (#857)
- Prints `<vdb>/cat/pf/pf.ebuild`, the directory with `-d`, `cat/pn` with `-p`; byte-identical to the host's `qwhich -I` for those (2026-11-29). The arguments are atoms matched exactly.
- Only the `files` backend has paths; on `sqlite` and `redb` it exits 2 saying so.
- The tree (`-t`, the default of the original) and binary packages (`-b`) need the repository layer (#858) and the binpkg code (#859): "not implemented yet", exit 2.
