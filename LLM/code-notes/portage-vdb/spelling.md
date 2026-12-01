# crates/portage-vdb/src/spelling.rs
Path spellings.

## fn spellings
- Backlog #862 S3. Lifted out of sestante `qfile` so `portageq owners` and `qfile` share it: a path and, when its directory is a symlink, the same file under the directory's real path, since `CONTENTS` records the path the package installed.
