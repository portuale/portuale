# crates/sestante/src/applets/emirrordist/mod.rs
Files: `mod.rs` (dispatch, repo selection, layout math, fetch/deletion orchestration), `opts.rs` (option table, env defaults, validations), `check.rs` (Manifest scan, per-file check, unused walk, deletion), `logs.rs` (rows, summary, log files), `db.rs` (line-oriented database), `fetch.rs` (network and filesystem fetch), `content.rs` (content-hash database).
`emirrordist`: Portage's distfiles mirroring tool; `--mirror` is its only action, and a run without it is a usage error.
## fn run
Own implementation of Portage's `emirrordist` (read for behaviour only). Owner decision
2026-11-30: in scope. The applet checks `--distfiles DIR` against the `DIST` lines of
the Manifests of the chosen repository (`--repo NAME`; else the only configured repository — the
`main-repo`/all-repositories fallback was replaced by the original's one-repository rule, see "module split").
One row per finding: `missing` (named, not in DIR), `bad` (size or any supported Manifest hash differs; checked on
the whole file read into memory through `portage_binpkg::bytes_hex_digest`, so a multi-GB distfile costs its size
in RAM: acceptable for this slice, streaming would need a new digest entry point), `unused` (a plain file nothing
names), then a summary line. `--json`: one object per row plus `{"status":"summary",...}`.
- Distfile names come from every Manifest of every ebuild of the repository, not from SRC_URI evaluated under USE
  (so `--ignore-use` is the only behaviour; the flag is accepted and ignored).
- Exit codes: 0 when the mirror run completed, even when a fetch failed (see "fetching"); 2 for usage
  (including a run without `--mirror`), I/O, or an unsupported layout. There is no exit 1.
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

## fn manifest_dists
- With `--delete` the scan must be whole: an unreadable directory of the repository, or a `Manifest` that exists and cannot be read, is an error (`nothing was deleted`), because the files it names would look unused (backlog #1148, charter property 5). Without `--delete` it is a warning.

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
  `:457-459`). A run without it, and without `--version`/`--help`, prints the
  usage and exits 2 after the option validation, the point where the original
  raises `No action specified` (capture `LLM/evidence/09.968/t2-action.txt`).
  A mirror run checks every Manifest name, fetches what is missing/bad, then
  runs the deletion phase. The comparison-only `need_fetch` path is gone: a
  file with nothing to fetch stays `skipped`, as the original's
  `FetchIterator` does.
- A stray positional word is refused (`no arguments are taken`). The original
  passes it through `parse_known_args` (`main.py:229`) and ignores it; the same
  capture shows `--mirror stray-word` and `--mirror --no-such-option` both exit
  0 there. Refusing both is a decided difference, pinned by
  `stray_positional_is_refused` and `json_rows_and_usage_errors`: a word the
  port cannot place is more likely a mistake than something to ignore.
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
  skipped. The original only puts `strict` into `settings.features`; the mirror
  path never reads it, so `y` and `n` behave identically there
  (`LLM/evidence/09.968/t3-strict.txt`): a malformed line is silently dropped
  and the `SRC_URI` name reports `digest entry missing`, an unknown digest is
  kept and the file reports `incomplete digests`, and a name listed twice is
  merged with the last line winning. The port's refusals are decided
  differences, kept so a line it cannot read or verify is never used.
- `--whitelist-from` takes a file or a directory; the directory is walked
  depth-first with one ascending sort per directory, skipping dot files, `~`
  backups and VCS directories (`_recursive_file_list`, `main.py:415-435`).
- `--symlinks`, `--content-db`, `--mirror-overrides`, `--mirror-skip`,
  `--restrict-mirror-exemptions`, `--seed` (hidden, tests) are parsed; the
  first two are consumed by T10/T11 below.

## db.rs — the database format (T8; decision D3)

Decision D3: a new line-oriented file, not Python `shelve`/dbm compatibility.
Format: first line `# sestante emirrordist db 1`, then `key<TAB>value` rows,
keys sorted. `Db::open(path, dry)` reads it; a missing file is empty; any other
first line (e.g. Portage's shelve at the same path) is refused with a message
naming the path and "not a sestante emirrordist database", and its bytes are
never touched. `set`/`remove` are in memory; `commit` refuses a tab or newline
in a key or value, writes `<path>.emirrordist-tmp`, then renames. A dry run
never writes, even when `commit` is called.

Values per database:
- deletion: `<scheduled-time>` seconds;
- recycle: `<size> <time>` (size kept to notice a replaced file);
- distfiles: `<cpv>`;
- content: `digest:<ALGO>:<hex>` -> name and `filename:<name>` -> `<ALGO>:<hex>`.

## deletion and recycle (T8)

- `--deletion-db` and `--deletion-delay` require each other;
  `--scheduled-deletion-log` requires the database; `--recycle-db` requires
  `--recycle-dir` (`main.py:99-120,305-328,396-402`). The messages are the
  original's, captured in `LLM/evidence/09.889/t7-capture.txt`.
- `check::delete_unused` mirrors `DeletionIterator.py:73-110`: a file named by a
  Manifest, whitelisted, or present in `--distfiles-local` drops its database
  row; an unused file gets a row at `now` and stays; once
  `row_time + delay <= now` it is removed (or moved to `--recycle-dir`) and the
  row is dropped. Rows for names no longer unused are pruned. Without a database
  (or without `--delete`) the behaviour is the old immediate one.
- `check::expire_recycle` mirrors `MirrorDistTask.py:80-137`: a direct child of
  `--recycle-dir` gets a `size time` row; a changed size restarts the clock;
  `time + delay < now` unlinks it and drops the row; rows without a file are
  dropped. The comparison is strict (`<`), so the default 60 days
  (`5184000` s) expires at 5184001, not 5184000. Unlinks go through
  `plain_inside`, so only a plain file directly inside the recycle directory
  can be removed.
- `--distfiles-db` gets a `name -> cpv` row from the Manifest scan (the scan
  already knows the owner), not only from the fetch path. The original writes it
  in `FetchTask._start`; doing it earlier keeps the cpv available to the T9 logs
  even before any fetch, a decided difference recorded here and pinned by
  `distfiles_db_maps_each_name_to_its_cpv`.
- `--scheduled-deletion-log` (`MirrorDistTask.py:139-176`) groups the remaining
  rows by `max(row_time + delay, now)` formatted `%Y-%m-%d` (UTC), writes a date
  line then `\t<name>\t<cpv>` (cpv from the distfiles db, else `unknown`), using
  the same temp+rename writer as the other logs. Dry runs write nothing.

### clock for pinned tests

`crate::applets::args::now(&Parsed) -> i64` returns `--now=EPOCH` when given,
else the wall clock. Signature is exactly `pub fn now` in `applets/args.rs`; it
is shared with the T14 `qlop -r` work. `emirrordist` takes it once per run; all
database times, recycle expiry and the scheduled log use that value, so a test
with `--now` pins every date.

### step-8 review — every write site

The module writes only here; every path is under a directory the user named:
1. `db::Db::commit` — the four database files (`--deletion-db`, `--recycle-db`,
   `--distfiles-db`, `--content-db`), always `<path>.emirrordist-tmp` then a
   rename; dry runs skip it.
2. `check::delete_unused` / `check::expire_recycle` — `remove` (unlink) and
   `recycle` (rename, or copy-then-unlink across devices) after `plain_inside`;
   expiry only inside `--recycle-dir`.
3. `fetch::install` — the primary layout path under `--distfiles` (rename of the
   verified temp file, copy fallback across devices) and the secondary layout
   links, each made at a temporary name and renamed.
4. `fetch::fetch_one` — the `._emirrordist_fetch_.<pid>.<n>` temp file in
   `--temp-dir` (else `--distfiles`), deleted on failure and on a bad digest;
   `--fetch-log-dir/<name>.log` (appended, removed on success).
5. `logs` — `--success-log`, `--failure-log`, `--deletion-log`,
   `--scheduled-deletion-log`, each `<path>.emirrordist-tmp` then a rename.
Nothing writes to the repository, the VDB or the live system.

## logs, -v and counters (T9)

- Log lines are `cpv\tfile\tmsg` when `--distfiles-db` is present and bare file
  names otherwise (the old format is a decided difference; the original always
  has the cpv, `Config.py:122-143`). Failure messages are the check status
  (`missing`) or its detail (`SHA256 differs from the Manifest`); success and
  deletion lines use `ok` / `removed`.
- `-v` prints one `emirrordist: <status> <name>` line per row on stderr, then the
  five `MirrorDistTask._summary` counters (`:178-191`): failed to fetch, deleted,
  deletion scheduled, added files, added bytes. `-vv` adds one `ok` line per
  good file plus the distfiles and repository names. Stdout is unchanged at any
  level; the original lowers its logger level by 10 per `-v`
  (`main.py:29-35,452-454`).
- `--verify-existing-digest` is accepted and ignored: an existing file is always
  verified (decided difference, `FetchTask.py:134-145`).

## fetching (T10; decision D4, capture `LLM/evidence/09.889/t10-fetch.txt`)

Order (`FetchTask.py:214-296`): `--distfiles-local`, then `--recycle-dir`, then
URIs. The filesystem source must match size and digest (`verify_digests`); a
good one is installed without network.

Network:
- `mirror://` names are expanded from the repository's
  `profiles/thirdpartymirrors` plus `--mirror-overrides`; `--mirror-skip` clears
  a name; candidates are shuffled with `Lcg`, seeded by `--seed` (hidden) or the
  run clock, so tests pin the order. Plain URIs keep SRC_URI order.
- The command is Portage's emirrordist line verbatim (`FetchTask.py:28`), not
  make.globals' FETCHCOMMAND:
  `wget -c -v -t 1 --passive-ftp --no-check-certificate --timeout=60 -U "Portage (Gentoo, gentoo.org) emirrordist" -O "${DISTDIR}/${FILE}" "${URI}"`.
  It is expanded with `portage_fetch::expand_and_split` and spawned directly (no
  shell), stdin from `/dev/null`, stdout+stderr captured.
- `--tries` (default 10, 0 unlimited) drives `next_uri`, a line-for-line port
  of `_next_uri` (`FetchTask.py:274-296`): mirror groups in `SRC_URI` order
  before the primaries while more than half the budget is left, the primaries
  always tried, even past the budget (capture
  `LLM/evidence/09.968/t5-tries.txt`). `--tries 0` stays unlimited as a
  decided difference (Q37 in `LLM/portage-quirks.md`).
- A bad size/digest deletes the temp file and tries the next URI; a good one is
  renamed to the primary layout path (`ensure_dirs` + `fs::rename`, copy
  fallback), then the secondary layouts get hardlinks, or relative symlinks with
  `--symlinks` (`FetchTask.py:528-613`).
- `--fetch-log-dir` receives the merged wget output per file and is removed on
  success.
- `RESTRICT` is read as `use_reduce(flat=True, matchnone=True)`
  (`FetchIterator.py:168-176`): every `flag? ( ... )` and `!flag? ( ... )`
  group is dropped, nested groups included, without consulting `USE`; a plain
  `mirror`/`fetch` token still applies. An unbalanced string skips every
  distfile of the cpv and writes `<cpv>\t\tuse_reduce exception <msg>` to the
  failure log (`restrict_unconditional`; capture
  `LLM/evidence/09.968/t4-restrict.txt`). `RESTRICT=fetch` drops every URI
  without `fetch+`/`mirror+`; `RESTRICT=fetch` or `mirror` drops `mirror://`
  URIs unless `mirror+` or the mirror name is in `--restrict-mirror-exemptions`
  (`FetchIterator.py:190-217`); a file with nothing left to fetch is skipped
  silently.
- `-j` fetches on that many threads (`std::thread::scope`); `--load-average`
  over `/proc/loadavg` drops to one. Results are applied in job order, so rows
  and logs do not depend on the thread count. Each thread has its own
  `Counters`; the parent merges them.
- A mirror run's exit status is 0 even when a fetch failed (the original logs
  failures and continues); missing/bad rows carry `fetch failed: ...` and the
  failure log gets the line.

## content-hash (T11; decision D3)

- `parse_structure` accepts `content-hash ALGO CUTOFFS` alongside
  `filename-hash`; the path is the Manifest digest of the file's own content cut
  into directory levels, with the whole digest as the last element
  (`fetch.py:ContentHashLayout`; `Layout::path`).
- `--delete` or `--mirror` with a content-hash structure requires `--content-db`
  (`main.py:151-155,460-465`), message
  `content-hash layout requires --content-db to be specified`.
- `content::ContentDb` keeps both directions in one `Db` (`ContentDB.py:31-67`):
  `digest:<ALGO>:<hex> -> name` and `filename:<name> -> <ALGO>:<hex>`;
  `remove(name)` drops both. A successful fetch adds the file's digest; a
  deletion removes it. `unused_files` translates an on-disk digest back to its
  distfile name through this database before applying the whitelist and
  `file_owners` checks.

## decided differences (no backlog numbers)

- A stray positional word (and an unknown option) is refused; the original's
  `parse_known_args` ignores both, pinned by `stray_positional_is_refused`.
- Success, deletion and failure logs without `--distfiles-db` stay bare
  names. The original always writes `cpv<TAB>file<TAB>msg`
  (`Config.py:122-143`; `FetchTask.py:159`, `DeletionTask.py:128`) because its
  fetch and deletion tasks hold the cpv; the port has one only when the user
  asks for the database, so it does not invent one. Pinned by
  `success_and_deletion_logs_without_a_db_carry_bare_names` and
  `failure_log_lines_carry_the_cpv`.
- `--distfiles-db` is filled during the Manifest scan, before any fetch; the
  original writes a name only when its fetch starts (`FetchTask.py:60-67`).
  The scan already knows the owner, so the earlier write is a decided
  difference, pinned by `distfiles_db_maps_each_name_to_its_cpv`.
- `--strict-manifests`: under `y` the port refuses a malformed DIST line or an
  unknown digest name (rc 2, naming the Manifest); the original applies no such
  check while mirroring and reports the file as a failed fetch instead
  (`incomplete digests`, `digest entry missing`; `LLM/evidence/09.968/t3-strict.txt`).
  Pinned by `strict_manifests_unknown_digest` and `strict_manifests_malformed_line`.
- A name listed twice in one Manifest with different sizes uses the **first**
  line; the original merges the lines and lets the last size and digest win.
  Such a Manifest contradicts itself, so reporting the mismatch (rather than
  silently picking either line) is the decided difference, pinned by
  `strict_manifests_duplicate_name`.
- `--tries 0` is unlimited; the original then tries primaries only and never
  a mirror (Q37), pinned by `next_uri_tries_zero_is_unlimited`.
- The repository default rule no longer prefers `[DEFAULT] main-repo`; it is the
  original's one-repository rule.
- The check streams each file through `portage_fetch::verify_digests_reader`
  (64 KiB) instead of reading it whole into memory, pinned by
  `check_streams_a_large_file` (512 MiB sparse file, peak RSS 7328 KiB where
  the whole-file read peaked at 531312 KiB) and the `check_digest_boundaries`
  unit test; `-j` parallelism is unchanged (the phase was already parallel,
  #975 only bounded the memory).
