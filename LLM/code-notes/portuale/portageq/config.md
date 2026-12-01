# crates/portuale/src/portageq/config.rs
Config queries.

## fn lookup
- Owner decision (2026-12-01): for `envvar` the process environment wins over the config files (the layer order of `emerge --info`). The incremental keys (`CONFIG_PROTECT`, `CONFIG_PROTECT_MASK`, `ENV_UNSET`, `FEATURES`) use `Config::resolved_incremental`, which already stacks the environment tokens. Portage prints `PKGDIR` as `<root>//pkgdir` from a trailing `/` of the config root; portuale prints the normalised value.

## fn filter_protected
- Portage `portageq:492-493`: prints the lines that ARE protected, rc 2 when any line was rejected (relative path with no cwd, outside `<eroot>`). Each line is a plain path, no CONTENTS form. `is_protected` is the merge code's own longest-prefix test (`ebuild_merge/protect.rs`); a mask entry that is not a directory matches its exact path only.

## fn vdb_path
- Always `<ROOT>/var/db/pkg`, never a database file, so a script that walks it keeps working on sqlite/redb. A FUSE mount point (rw FUSE backend) is not consulted (residue).

## fn colormap
- `color::phase_colormap_export()`: the same ten `PORTAGE_COLOR_<K>=$'...'` lines the phase environment gets, honouring `color.map`.
