# crates/portuale/src/emerge_build/resume_binpkgs.rs

## module
- #1194: `--resume` of a binary installed the highest `BUILD_ID`, not the one the failed run had chosen, with rc 0 and no message. The list now carries `resume["binpkgs"]` in Portage's shape (`Scheduler.py:2738`).
- Not copied: Portage's `_loadResumeCommand` (`depgraph.py:12575-12590`) leaves the last rejected candidate selected when no candidate matches the saved identity (`LLM/portage-quirks.md`).

## fn saved_binpkgs
- The identity is read from the `Packages` record of the entry's `(BUILD_ID, BUILD_TIME)`: the local pool for a `$PKGDIR` entry, the binhost index for a remote one. Called before the merge starts, since a merge can rewrite the indexes.
- An entry without a record gets no `binpkgs` row and resumes like a list from an older portuale.

## fn find_saved_binpkgs
- All four of `BUILD_ID`, `BUILD_TIME`, `MTIME`, `SIZE` must be equal. `$PKGDIR` is tried first, then the binrepos, so a binhost build downloaded in between still resolves.
- A `$PKGDIR` record must also name a file of the recorded size. The file's own mtime is not compared: under `pkgdir-index-trusted` the index is the record of the build, and the merge verifies the digests.
