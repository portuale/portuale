# crates/portage-util/src/write_exec.rs
Test helper shared by the multi-threaded test binaries.

## fn write_exec
- #1139 (after #1126, which added the same helper to `crates/sestante/tests/support/mod.rs`). `ETXTBSY` is a cross-thread descriptor race: a `Command` fork taken while any thread holds the script open for writing keeps the inode's write count until that child execs. Writing from a child process means this process never holds such a descriptor.
- Needed only where the script is executed directly (by path or through `PATH`). A script run as `sh script` is only read.
- `portage-fetch`'s `stub_fetch_script` keeps its own answer, a lock around every write and spawn (`SPAWN_SERIAL`).
