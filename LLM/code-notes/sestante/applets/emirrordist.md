# crates/sestante/src/applets/emirrordist.rs
`emirrordist`: the dry-run half of Portage's `emirrordist`, comparing a distfiles directory with the repository's Manifests; it never fetches.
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
- Accepted and ignored: `--fetch-log-dir` and `--temp-dir` (validated as writable directories; only the
  fetch flow uses them), `--distfiles-db`, `--restrict-mirror-exemptions`, `--ignore-use`,
  `--verify-existing-digest` (verification is always done), `--mirror`, `--changed-log`,
  `--scheduled-deletion-log`, `--deletion-db`, `--recycle-db`. Everything that needs a fetch or a
  database of delayed deletions is not done. `--jobs`, `--load-average` and `--tries` are validated
  and described under S2; `--distfiles-local` is honoured there.
- `--deletion-delay` / `--recycle-deletion-delay` are accepted and not validated at all (the original
  requires an int and pairs each with its db): they belong to S3's deletion database (plan 09.870 §4).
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

## fetch S2 (2026-11-30, plan 09.870; read-only options honoured, #870)

`-j/--jobs` is real: the Manifest check phase runs on that many threads
(`check_all`; default one thread, `-j N` is opt-in), and the rows are sorted
afterwards so output never depends on the thread count. The default is a
decided difference from `nproc`: a check reads each whole distfile into
memory, so N threads would peak at N files. It matches Portage's own default
(`AsyncScheduler.py:15-17` leaves `max_jobs` at 1 when `--jobs` is absent).
A count below one is refused with exit 2 although argparse's `type=int`
accepts it and `TaskScheduler(max_jobs=0)` would then schedule nothing: a
silent no-op check is worse than a usage error (decided difference).
Portage 3.0.83 runs fetch then delete under
`TaskScheduler(max_jobs=jobs)` (`_emirrordist/MirrorDistTask.py:33-38`);
parallel fetching is plan §4 S5, still owner-gated. `--load-average` is a
validated float (garbage exits 2 like argparse's `type=float`;
`main.py:53-58`) that drops the check phase to one thread when
`/proc/loadavg` is over it (the scheduler load gate itself is S5). Decided
differences: `nan`/`inf` are refused though argparse's `float` accepts them;
the gate is strict `>` where `PollScheduler._can_add_job` blocks on `>=`
(`PollScheduler.py:188-189`); and it is sampled once before the check, not
re-checked every `_loadavg_latency` as `AsyncScheduler.py:84-95` does.
`--tries` is a validated integer, exit 2 on garbage like argparse's
`type=int` (`main.py:60-64`), with no effect until S5. `--temp-dir`,
`--fetch-log-dir` and `--distfiles-local` must be writable directories when
given (`main.py:330-337`, `:366-377`, `:404-413`); only the fetch flow uses
the first two (S5). Decided difference: the test is `is_dir` plus the mode's
write bits (`Permissions::readonly`), not `os.access(W_OK|X_OK)` on the
normalised absolute path (`main.py:331-337`), so a 0555 directory is refused
even for root and ACLs are not consulted.
`--distfiles-local` must be a writable directory and exempts the names it
holds from unused/deleted, mirroring
`DeletionIterator.py:73-79`; the copy-from-local fast path
(`FetchTask.py:217-222`) waits for S5. `--distfiles-db` stays
accepted-and-ignored: it is a Python `shelve`/dbm cpv map
(`Config.py:71-74,92-120`) with no Rust reader in the tree, so the format
decision is S3's (see the plan §6.2).

## residue (2026-11-30, #870 — owner-gated, plan 09.870 §4 S3/S5/S6)

Real fetching (fs mirrors, `mirror://` expansion in random order, plain
SRC_URI, the emirrordist-specific `wget -t 1` line at
`_emirrordist/FetchTask.py:28`, temp file in `--temp-dir`/distfiles,
atomic rename, layout hardlinks, per-file `--fetch-log-dir` transcripts),
the deletion/recycle/distfiles/content shelve databases with their delays
and expiry, `--scheduled-deletion-log`, the content-hash layout,
`--mirror`/`--version`/env-defaults/table-parity options (S1), and the
cpv-tab log format with `-v` levels and summary counters (S4) are all in
the plan with their original file:line citations and the exact network and
off-distfiles write sites (§3) for the owner's review. `portage-fetch`
already owns the reusable halves: `flatten_src_uri`,
`resolve_mirror_candidates`, `download_with_commands{,_quiet}`,
`verify_digests{,_reader}`, and `layout.rs::MirrorLayout::get_path`.
Proposed backlog numbers 892–897 (re-scan before filing, never reuse).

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
