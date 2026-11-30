# crates/sestante/src/applets/emirrordist.rs

## fn run
Own implementation of the dry-run half of Portage's `emirrordist` (read for behaviour only). Owner decision
2026-11-30: in scope, low priority, no network ever. The applet compares `--distfiles DIR` with the `DIST` lines of
the Manifests of the chosen repository (`--repo NAME`; else the repository marked main in `repos.conf`; else all).
One row per finding: `missing` (named, not in DIR), `bad` (size or any supported Manifest hash differs; checked on
the whole file read into memory through `portage_binpkg::bytes_hex_digest`, so a multi-GB distfile costs its size
in RAM: acceptable for this slice, streaming would need a new digest entry point), `unused` (a plain file nothing
names), then a summary line. `--json`: one object per row plus `{"status":"summary",...}`.
- Distfile names come from every Manifest of every ebuild of the repository, not from SRC_URI evaluated under USE
  (so `--ignore-use` is the only behaviour; the flag is accepted and ignored).
- Exit codes: 0 consistent (unused files alone do not matter), 1 a dry run found missing or bad files, 2 usage,
  I/O, unsupported layout, or a real run that would have to fetch. A real run with missing or bad files stops
  before it removes anything and writes only the success and failure logs.
- Accepted and ignored: `--jobs/-j`, `--fetch-log-dir`, `--distfiles-db`, `--distfiles-local`,
  `--restrict-mirror-exemptions`, `--ignore-use`, `--verify-existing-digest` (verification is always done),
  `--mirror`, `--changed-log`, `--scheduled-deletion-log`, `--deletion-db`, `--deletion-delay`, `--temp-dir`,
  `--recycle-db`, `--recycle-deletion-delay`, `--load-average`, `--tries`. Everything that needs a fetch or a
  database of delayed deletions is not done.
- `--whitelist-from FILE`: names (one per line, `#` comments) never reported unused and never deleted.
- The distfiles directory is taken literally as given (not joined to `--root`); the repository is read under `--root`.
- Layout: `layout.conf` in DIR (or `--layout-conf FILE`, which must exist). `[structure]` entries ordered by key:
  `flat` and `filename-hash ALGO CUTOFFS` (cutoffs are bit counts, multiples of 4, colon separated: `8:4` is a
  two-digit then a one-digit directory), the same meaning as Portage's `FilenameHashLayout`. The first entry is
  where a missing file is expected; a file found in any listed layout counts. Other structures (content-hash)
  exit 2. A file named by a Manifest but placed in the wrong hash directory is "missing", the stray copy is not
  listed unused because its name is wanted.
- Logs (`--success-log`, `--failure-log`, `--deletion-log`): sorted names, one per line, written only when given
  and never in a dry run (a note goes to stderr).

## fn plain_inside
Step 8 review of every write and delete site. Sites: `remove` (unlink), `recycle` (rename, or copy-then-unlink
across devices), `write_log` (three log files). Nothing else writes.
1. `unused_files` lists candidates from `read_dir` of DIR, and of the hash directories the layout names. A
   candidate must be a regular file by `symlink_metadata`: links are never listed. Hash directories must be real
   directories (not links) named by lowercase hex of the exact length, so a symlinked `ab` pointing outside is
   not entered. No recursion beyond the layout's depth; hidden files, lock files and `layout.conf` are skipped.
2. `remove` and `recycle` first call `plain_inside`: only normal components below DIR (no `..`), the path is a
   regular file and not a link, and the canonical parent starts with the canonical DIR (a link in the middle of
   the path cannot lead outside). Only then does `remove_file` unlink the name, or `rename` move it.
3. `recycle` never overwrites: an existing target is an error. The recycle directory must exist. The cross-device
   fallback copies to `<target>.emirrordist-tmp`, renames, then unlinks the source; a failed copy removes the
   temporary file. A race between the check and the unlink is accepted, as in `eclean`.
4. `write_log` writes `<log>.emirrordist-tmp` beside the log and renames it over the log (a link at the log path
   is replaced, not followed); the temporary file is removed on failure. Logs may be anywhere the user names.
5. Dry run never reaches any of these: the delete branch needs `!dry && delete`, and the log branch needs `!dry`.
   `--delete` without `--dry-run` but without needing a fetch is the only way a file is removed.
