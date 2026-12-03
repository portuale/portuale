# crates/sestante/src/applets/emirrordist/mod.rs
Files: `mod.rs` (dispatch, repo selection, layout math), `opts.rs` (option table, env defaults, validations), `check.rs` (Manifest scan, per-file check, unused walk, deletion), `logs.rs` (rows, summary, log files).
`emirrordist`: Portage's distfiles mirroring tool; without `--mirror` it keeps the comparison-only action described below.
## fn run
Own implementation of the dry-run half of Portage's `emirrordist` (read for behaviour only). Owner decision
2026-11-30: in scope, low priority, no network ever. The applet compares `--distfiles DIR` with the `DIST` lines of
the Manifests of the chosen repository (`--repo NAME`; else the only configured repository — the
`main-repo`/all-repositories fallback was replaced by the original's one-repository rule, see "module split").
One row per finding: `missing` (named, not in DIR), `bad` (size or any supported Manifest hash differs; checked on
the whole file read into memory through `portage_binpkg::bytes_hex_digest`, so a multi-GB distfile costs its size
in RAM: acceptable for this slice, streaming would need a new digest entry point), `unused` (a plain file nothing
names), then a summary line. `--json`: one object per row plus `{"status":"summary",...}`.
- Distfile names come from every Manifest of every ebuild of the repository, not from SRC_URI evaluated under USE
  (so `--ignore-use` is the only behaviour; the flag is accepted and ignored).
- Exit codes (comparison action): 0 consistent (unused files alone do not matter), 1 a dry run found missing or
  bad files, 2 usage, I/O, unsupported layout, or a real run that would have to fetch. A real run with missing or
  bad files stops before it removes anything and writes only the success and failure logs. A `--mirror` run
  fetches instead and returns 0 even when a fetch failed (see "fetching").
- What used to be accepted and ignored is now implemented in the sections below: `--fetch-log-dir`,
  `--temp-dir`, `--distfiles-db`, `--restrict-mirror-exemptions`, `--mirror`, `--scheduled-deletion-log`,
  `--deletion-db`, `--recycle-db`, `--distfiles-local`, `--tries`, `-j`, `--load-average`, and the content-hash
  layout. `--changed-log` stays accepted and ignored (it is not in the original's table) and `--ignore-use` has
  no effect because names come from the Manifest, not SRC_URI.
- `--deletion-delay` / `--recycle-deletion-delay` are validated integers, paired as the original pairs them
  (see "deletion and recycle").
- `--whitelist-from FILE`: names (one per line, `#` comments) never reported unused and never deleted.
- The distfiles directory is taken literally as given (not joined to `--root`); the repository is read under `--root`.
- Layout: `layout.conf` in DIR (or `--layout-conf FILE`, which must exist). `[structure]` entries ordered by key:
  `flat` and `filename-hash ALGO CUTOFFS` (cutoffs are bit counts, multiples of 4, colon separated: `8:4` is a
  two-digit then a one-digit directory), the same meaning as Portage's `FilenameHashLayout`. The first entry is
  where a missing file is expected; a file found in any listed layout counts. `content-hash` is accepted (see
  the content-hash section); any other structure exits 2. A file named by a Manifest but placed in the wrong hash
  directory is "missing", the stray copy is not listed unused because its name is wanted.
- Logs (`--success-log`, `--failure-log`, `--deletion-log`): sorted, written only when given and never in a dry
  run (a note goes to stderr). Without `--distfiles-db` a line is a bare name; with it the line is
  `cpv<TAB>file<TAB>msg` (see "logs, -v and counters").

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

Historical scope note, kept for the record: plan 09.889 implemented the items
below; the sections above are the current behaviour.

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

## module split (2026-12-03, plan 09.889 T7)

`emirrordist.rs` (774 lines) became `emirrordist/` with `mod.rs` (dispatch, repo
selection, layout math), `opts.rs` (`Opts`, `parse`, validations), `check.rs`
(Manifest scan, `check`, `unused_files`, deletion), `logs.rs` (`Row`, `show`,
`summary`, log writers). The first step was a pure move: the same functions in
the same order, the same output, tests unchanged. `applets/mod.rs` needed no
edit (`mod emirrordist;` resolves both shapes).

## fn run — action and option parity (T7)

- `--mirror` is the original's only action (`main.py:210-216`, required at
  `:457`). Without it this port keeps the comparison run: a decided difference,
  so existing invocations (and the earlier S2 behaviour) keep working
  (`run` branches on `Opts::mirror`). A mirror run checks every Manifest name,
  fetches what is missing/bad, then runs the deletion phase; the comparison run
  still stops before touching anything when a fetch would be needed.
- `--version` prints `emirrordist (sestante) <CARGO_PKG_VERSION>` (the applet
  banner convention, `eix`); the original prints `Portage <version>`, a decided
  difference.
- `EMIRRORDIST_DEFAULT_OPTS` is split on whitespace and prepended to argv unless
  `--ignore-default-opts` is given (`main.py:37-41,256-263`); because the
  combined list is reparsed, a later command-line option wins over one from the
  environment.
- `--distfiles` must be an existing writable directory, message
  `--distfiles '<path>' is not a writable directory` (`main.py:339-350`;
  capture `LLM/evidence/09.889/t7-capture.txt`). A `--distfiles`-less run keeps
  the older `--distfiles is needed` wording so existing tests and users see
  stable text. Writability is the mode test (no `os.access`), as for the other
  directories below.
- Repository selection follows `main.py:265-277` exactly: an explicit `--repo`
  must name a configured repository (`Unable to locate repository named '<x>'`),
  else the run proceeds only when there is exactly one repository
  (`--repo option is required`). The "[DEFAULT] main-repo" preference is gone:
  the original never consults it, and one repository needs no flag.
- `--config-root` moves where `repos.conf` is read; `--repositories-configuration`
  supplies an INI text instead (`main.py:67-74,249-254`). The text parser keeps
  `[name]` + `location` pairs only, which is all a mirror needs.
- `--strict-manifests y|n` (`main.py:75-80,437-441`) is applied while the
  Manifest is read: under `y`, a malformed DIST line, an odd digest list or an
  unknown digest name is an error naming the Manifest; otherwise the line is
  skipped (a decided difference: Portage hands such input to its own Manifest
  reader, which may be stricter).
- `--whitelist-from` takes a file or a directory; the directory is walked
  depth-first with one ascending sort per directory, skipping dot files, `~`
  backups and VCS directories (`_recursive_file_list`, `main.py:415-435`).
- `--symlinks`, `--content-db`, `--mirror-overrides`, `--mirror-skip`,
  `--restrict-mirror-exemptions`, `--seed` (hidden, tests) are parsed; the
  first two are consumed by T10/T11 below.
