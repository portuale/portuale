# crates/sestante/src/applets/revdep_rebuild.rs
`revdep-rebuild -p`: report only. Nothing writes and no package manager runs; without `-p` it exits 2.

## fn scan
- Every `obj` line of every installed package whose file exists under `--root` and starts with the ELF magic is parsed by a small reader (32/64 bit, either byte order): `PT_LOAD` maps the `DT_STRTAB` address, `DT_NEEDED`, `DT_RPATH` and `DT_RUNPATH` give the names.
- Only a file with an execute bit, or named `*.so`, `*.so.*` or `*.a`, is checked (gentoolkit `collect.py`, `collect_libraries_from_dir` / `collect_binaries_from_dir`). This is what keeps foreign-architecture firmware such as `wlanmdsp.mbn` (mode 0644, `NEEDED CORE_USER.so`) out of the report; no mask covers `/lib/firmware`.
- A soname is found when a file of that name exists in the run path (`RUNPATH`, else `RPATH`; `$ORIGIN` is the file's directory), then the `etc/ld.so.conf` directories (includes with `*`/`?` patterns, depth 8), then `/lib /usr/lib /lib64 /usr/lib64`, all under `--root`. A name with a slash is checked as a path.
- A soname not found on disk but whose file name belongs to some installed package's `CONTENTS` is treated as provided (it is a qcheck matter, not a broken link).
- Not checked: the machine or word size of the library found, `LD_LIBRARY_PATH`, the ld.so cache, `hwcap` lines.
- Result: one line per broken file, then `category/name:slot` atoms (slot without sub-slot) to rebuild. Exit 0 nothing broken, 1 broken, 2 usage.

## struct Masks
- gentoolkit `revdep_rebuild/settings.py`, `parse_revdep_config` and `_parse_dirs_to_set`: the environment, then every file of `<root>/etc/revdep-rebuild/`, lines of the exact form `NAME="..."` (commented lines do not match; unquoted or single-quoted values are ignored). `make.conf` is not read. `-*` ends the directory list. `/lib/modules`, `/lib32/modules`, `/lib64/modules` are always masked (`analyse.py`, `analyse`).
- `SEARCH_DIRS` is not read: gentoolkit uses it to add places to search for files, and `scan` already takes every file the packages own. The `.la` check of gentoolkit is not ported.
- `LD_LIBRARY_MASK` hides a needed name and also a file of that name.
- The globs know `*` and `?`, not `[...]`.
