# crates/sestante/src/applets/revdep_rebuild.rs
`revdep-rebuild -p`: report only. Nothing writes and no package manager runs; without `-p` it exits 2.

## fn scan
- Every `obj` line of every installed package whose file exists under `--root` and starts with the ELF magic is parsed by a small reader (32/64 bit, either byte order): `PT_LOAD` maps the `DT_STRTAB` address, `DT_NEEDED`, `DT_RPATH` and `DT_RUNPATH` give the names.
- A soname is found when a file of that name exists in the run path (`RUNPATH`, else `RPATH`; `$ORIGIN` is the file's directory), then the `etc/ld.so.conf` directories (includes with `*`/`?` patterns, depth 8), then `/lib /usr/lib /lib64 /usr/lib64`, all under `--root`. A name with a slash is checked as a path.
- A soname not found on disk but whose file name belongs to some installed package's `CONTENTS` is treated as provided (it is a qcheck matter, not a broken link).
- Not checked: the machine or word size of the library found, `LD_LIBRARY_PATH`, the ld.so cache, `hwcap` lines.
- Result: one line per broken file, then `category/name:slot` atoms (slot without sub-slot) to rebuild. Exit 0 nothing broken, 1 broken, 2 usage.
