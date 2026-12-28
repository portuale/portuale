# crates/portuale/src/portageq/config.rs
Config queries.

## fn lookup
- Owner decision (2026-12-01): for `envvar` the process environment wins over the config files (the layer order of `emerge --info`). The incremental keys (`CONFIG_PROTECT`, `CONFIG_PROTECT_MASK`, `ENV_UNSET`, `FEATURES`) use `Config::resolved_incremental`, which already stacks the environment tokens. Portage prints `PKGDIR` as `<root>//pkgdir` from a trailing `/` of the config root; portuale prints the normalised value.
- Backlog #1318: `lookup` now asks `incremental_lookup` first for every `const.INCREMENTALS` key, `ACCEPT_LICENSE`/`ACCEPT_PROPERTIES`/`ACCEPT_RESTRICT` (Portage `config.py:2804-2871`), and every `USE_EXPAND`/`USE_EXPAND_UNPREFIXED` variable (Portage `config.py:3097-3135`). The old path returned the raw last scalar (`-*` tokens included, inherited layers lost).

## fn incremental_lookup
- Backlog #1318. Mirrors Portage `config.py::regenerate`: `ACCEPT_KEYWORDS` and the set-valued incrementals are sorted; `CONFIG_PROTECT` etc. come from `resolved_incremental`; `ACCEPT_*` are pruned at the last `*`/`-*` boundary (`prune_token_layers`) rather than folded; `USE` is the global fold (`global_use`); `USE_EXPAND` variables show the values present in the resolved USE, preserving the raw order then appending sorted extras (`use_expand_display_value`).
- Portage `config.py` uses `USE_EXPAND`/`USE_EXPAND_UNPREFIXED` names from the final config; unknown names fall through to the scalar/env lookup.

## fn global_use
- Backlog #1318. Reconstructs the global `USE` in `USE_ORDER` (`env.d`, main repo `make.defaults`, `features`, profile `defaults` layers, `conf`, `env`), then `use_force` add / `use_mask` remove and `ARCH` (`config.py:2901-3094`). `Config::use_flags` already holds most file layers but drops env.d, the repo layer and `ARCH`, so the env.d layer cannot be folded after the fact.

## fn filter_protected
- Portage `portageq:492-493`: prints the lines that ARE protected, rc 2 when any line was rejected (relative path with no cwd, outside `<eroot>`). Each line is a plain path, no CONTENTS form. `is_protected` is the merge code's own longest-prefix test (`ebuild_merge/protect.rs`); a mask entry that is not a directory matches its exact path only.

## fn vdb_path
- Always a directory, never a database file, so a script that walks it keeps working on sqlite/redb (S5 rule).
- Backlog #931 arm (c): with a rw `fuse`/`fuse.*` mount holding the VDB directory (read from `/proc/self/mountinfo`; S0.4 in `LLM/evidence/02.931/c-fuse.txt`), the answer is re-rooted at that mount point: the directory is canonicalized and the deepest matching rw-FUSE mount point replaces its prefix, so a spelling that reached the mount through a symlink comes back rooted at the mount point (a script on a rw-FUSE backend must write through it). Otherwise `<eroot>/var/db/pkg` is printed unchanged, which keeps Portage's mount-agnostic baseline (`bin/portageq:722-726`) on both S0 legs — leg c1 (the mount point as ROOT) prints the same directory string as Portage. A failed mountinfo read, or a VDB directory that cannot be canonicalized (it does not exist yet), falls back to the directory.
- Owner decision 2026-12-01: the divergence is intentional (scripts on a rw-FUSE backend need the mount point); it is never a database file path, and no database path is written anywhere.
- `vdb_path_for` is the pure seam: the command passes the real mount table, the test passes the captured line.

## fn colormap
- `color::phase_colormap_export()`: the same ten `PORTAGE_COLOR_<K>=$'...'` lines the phase environment gets, honouring `color.map`.
