# crates/sestante/src/ctx.rs
The read-only database handle every applet gets (#857, S0).

## struct ReadDb (#857)
- Holds a `Box<dyn InstalledDb>` and exposes reads only; `begin_write` and the other `WriteTxn` entry points are not reachable from it, which is the "no write path from `Ctx`" proof of plan §2 (a compile-time one). SQLite and redb are opened with `open_readonly`, so a missing file is an error and is never created (`a_missing_database_is_an_error_and_is_not_created`). `FilesDb` has no write mode until `begin_write` is called, and `the_database_is_not_changed_by_a_read` checks the generation stays the same.
- `--vdb=sqlite:PATH|redb:PATH|files` and `--root` come from `common.rs`; `files` reads `<root>/var/db/pkg`.
