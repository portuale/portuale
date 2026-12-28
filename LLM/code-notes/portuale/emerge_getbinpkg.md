# crates/portuale/src/emerge_getbinpkg.rs
`emerge --getbinpkg` / `--getbinpkgonly` execution: binhost index refresh, resolve, per-entry merge.

## module
- Portage `emerge --getbinpkg <atom>` / `--getbinpkgonly <atom>` execution: refresh each remote binhost's live index (in `--pretend` exactly like in a Portage merge, backlog #192), resolve the graph, then merge every resolved entry -- dispatching per entry on its `source` (a `Binary` candidate is downloaded+merged, anything else is built+merged from source).
- The `--pretend` half of `--getbinpkg`/`--getbinpkgonly` already shipped (Portage `bintree`'s `binrepos.conf`/`PORTAGE_BINHOST` parsing, remote binhost candidates from each binhost's `Packages` index, the `g` bracket column). This module is the other half: the live index refresh + the file download + the merge.
- `refresh_binhost_indexes` ports Portage `bintree._populate_remote`: fetch `<sync_uri>/Packages` (a `file://` binhost is read from its own directory) and best-effort-cache it at the same `<EROOT>/var/cache/edb/binhost/<host>/<path>/Packages` location `list_remote_binary_candidates` reads, with the fetched index handed to the resolver in memory. Runs BEFORE resolution, in `--pretend` exactly like in a Portage merge (Portage `actions.py:3752` passes `getbinpkg_refresh=True` unconditionally; `pretend` only selects the stale-fallback message, never skips the fetch, `bintree.py:917-920`, backlog #192), so the resolver sees the fresh pool.
- `run_merge_plan` iterates the resolved entries (already in dependency-first merge order), dispatching per entry on `source`: `Binary` -> `merge_one_binary_entry` (find its `Packages` record via `find_remote_binpkg`, `wget`/copy into `$PKGDIR`, `SIZE`-check, `ebuild_merge::merge_binpkg`); else -> `emerge_build::merge_one_source_entry`. Portage `--getbinpkg`'s own "prefer a binary, fall back to source" is the resolver's job, not this loop's; `--getbinpkgonly` (binary-only resolve) simply never produces a non-`Binary` entry.
- Compressed remote index (`Packages.gz` / `Packages.zst`): tried now (`refresh_binhost_indexes` fetches `Packages.<ext>` and pipes it through `gzip -dc` / `zstd -dc` into the plain `Packages` cache file), with plain `Packages` as fallback. Not modelled: `Packages.bz2`/`.lz4` and Portage's exact preference ordering.
- No live `layout.conf` negotiation (`binpkg-multi-instance`, path layout) -- the index `PATH` field (or the default `<cat>/<pf>.tbz2`) is trusted outright, same "trust the index" stance the `--pretend` half takes.
- Digest verification checks `SIZE` and every checksum field the `Packages` record carries (Portage `bintree`'s `_pkgindex_hashes` is `["MD5", "SHA1", "BLAKE2B", "SHA512"]` in 3.0.84; `_get_digests` collects every valid checksum key present and the verifier checks them all). A downloaded gpkg additionally has its internal `Manifest` (`DATA` BLAKE2B/SHA512 lines) and its GPG signature layer (detached `.sig` sidecars + clear-signed `Manifest`, Portage `_verify_binpkg` -- see `binpkg::GpgVerify`) verified at merge time (`binpkg::extract_binpkg` -> `verify_gpkg_manifest`).
- Remote `Packages` entries whose `CPV` fails to parse are skipped with Portage 3.0.84's `[<name>] Ignoring remote binpkg with invalid CPV in '<uri>': '<cpv>'` warning (`filter_invalid_remote_cpv`), instead of poisoning the refresh or reaching the exclude/format checks.

## fn hide_binhost_passwd
- Ports `fetch.py::_hide_url_passwd` verbatim (`fetch.py:73-74`): `re.sub(r"//([^:\s]+):[^@\s]+@", r"//\1:*password*@", url)`. Portage applies it to the binhost URL in its own `Error fetching binhost package info` line (`bintree.py:1794-1796`).
- The single global substitution is implemented exactly (same pattern and replacement text), so edge behaviour matches: a password containing whitespace is left alone (`[^@\s]+` cannot span it), while a user containing `/` is still masked (`[^:\s]+` allows it).

## fn wget_http_error
- Ports Portage `urllib.error.HTTPError`'s own `str` (`"HTTP Error {code}: {reason}"`, verified against the stdlib: `HTTPError(url, 500, "Internal Server Error", ...)` stringifies to exactly `"HTTP Error 500: Internal Server Error"`): recovers that shape from a captured wget transcript. wget's own `HTTP request sent, awaiting response... {code} {reason}` line carries the server's status line verbatim, so the reconstruction is byte-identical whenever the server sent a reason phrase. `None` when the transcript holds no response line (DNS failure, connection refused, ...): Portage would print its own urllib `URLError` string there, which wget cannot reproduce -- the caller falls back to the fetch summary instead (documented, not invented parity).

## fn binhost_fetch_warning
- Ports Portage `bintree._populate_remote`'s `except OSError` pair (`bintree.py:1793-1798`): the leading-blank-line `!!! [<name>] Error fetching binhost package info from '<url>'` line plus the `!!! [<name>] <detail>` line and its trailing blank line, as one stderr block. `detail` is Portage's `str(err)` -- the `HTTP Error 500: Internal Server Error` shape for a 500 (see `wget_http_error`), the fetch summary otherwise.

## fn binhost_no_timestamp_warning
- Ports Portage `bintree._populate_remote_repo`'s no-`TIMESTAMP` drop (`bintree.py:1722-1732`): `\n\n!!! [<name>] Binhost package index  has no TIMESTAMP field.\n` on stderr. The double space is Portage's own implicit concatenation (`"index " " has no ..."`). An unparseable `TIMESTAMP` takes the same arm when the response also has no `Last-Modified` (Portage only tests falsiness there) rather than Portage's `int()` `ValueError` unwind; a `Last-Modified` is used as the remote timestamp instead (#1383).

## fn binhost_unsupported_version_warning
- Ports the version-gate drop (`bintree.py:1735-1744`): Portage formats `header.get("VERSION")`, i.e. `None` when absent.

## fn refresh_binhost_indexes
- Portage `bintree._populate_remote`: refresh every binrepo's live `Packages` index and hand it to the resolver in memory -- in `--pretend` exactly like in a Portage merge (Portage `actions.py:3752` passes `getbinpkg_refresh=True` unconditionally; `pretend` only selects the stale-fallback message, never skips the fetch, `bintree.py:917-920`, backlog #192).
- S9 (#347): remote entries matching the effective `--getbinpkg-exclude` (or missing from a non-empty `--getbinpkg-include`) never reach the in-memory pool. Each binrepo's own keys fold with the CLI sets and conflicting atoms warn per repo (`GetbinpkgFilter::for_binrepo`, in refresh order — Portage populates before adjusting configs, so the CLI-overlap warning in `warn_getbinpkg_cli_overlap` prints after, S0 `g03-both`). The on-disk/EDB cache keeps the unfiltered index (a later run without the option is unpoisoned); local `PKGDIR` instances are never filtered.
- Per binrepo (Portage `_populate_remote_repo`): a `frozen` repo, or one whose cached index is still within its `TTL`, is used from cache with Portage's own `[name] Local copy of remote index is ... and will be used.` note (stdout); otherwise the remote index is fetched (a `file://` repo is read from its own directory, `Packages.gz` first like Portage; `http(s)` tries `Packages.gz` / `Packages.zst` / `Packages`); a fetched index with a `TIMESTAMP` no newer than the cache keeps the cache silently; a newer one (or any fetch with no cache to compare against) is cached with a fresh `DOWNLOAD_TIMESTAMP` and used -- the cache write is best-effort (an unwritable cache dir is ignored, `bintree.py:1819-1823`; only a write error on a *writable* dir warns, where Portage would re-raise); a failed fetch warns Portage's `!!! [repo] Error fetching ...` pair (stderr) and then -- `--pretend`: Portage's `[name] Local copy of unavailable remote index will be used due to --pretend` note (stdout), resolving from the stale cache; real merge: nothing more, and even a stale cache is dropped (Portage `pkgindex = None`, `bintree.py:1809`).
- A fetched index with no `TIMESTAMP` header and no HTTP `Last-Modified` (or an unparseable one) is dropped with Portage's own `!!! [name] Binhost package index  has no TIMESTAMP field.` (stderr, `bintree.py:1722-1732`); a fetched index whose `VERSION` is missing, unparseable, or newer than Portage's `_pkgindex_version` (`0`, `bintree.py:2429-2437`) is dropped with `!!! [name] Binhost package index version is not supported: '<ver>'` (`bintree.py:1735-1744`, `'None'` when the header is absent). `remote_ts` is the header `TIMESTAMP` when parseable, else the response's `Last-Modified` (Portage `_urlopen` copies `Last-Modified` into `headers["timestamp"]` and `_populate_remote_repo` uses it when present; portuale keeps header `TIMESTAMP` first and falls back to `Last-Modified`, #1383).
- Deliberate narrowings (all documented, none invented parity): see the bullets below.
- A failed refresh is NON-FATAL either way (backlog #175).
- Conditional-GET is implemented in `fetch_remote_index_text` (`If-Modified-Since: TIMESTAMP + 5 s`, 304 keeps the cache); the older note that it was not sent is obsolete.
- Either drop (no/unparseable `TIMESTAMP` and no `Last-Modified`, unsupported `VERSION`) discards even a stale cache for the run (Portage `pkgindex = None`), in `--pretend` exactly like in a non-pretend merge -- Portage draws no pretend distinction here.
- Not modelled: `--verbose`'s `Last-Modified` mismatch warning, `ssh://` transports, trust-helper/`gpkg_only` gating.

## fn refresh_one_binrepo
- Portage warns with `base_url` as configured (`bintree.py:1488,1795`).
- Frozen-repo short-circuit ports `if local_timestamp and (repo.frozen or not getbinpkg_refresh)` (`bintree.py:1528-1533`).
- `DOWNLOAD_TIMESTAMP + TTL` freshness ports `bintree.py:1535-1545`.
- Fetch-before-write ports Portage fetching first and only then trying `ensure_dirs` + the atomic write (`bintree.py:1463-1823`) -- never `create_dir_all`-then-abort like portuale used to (backlog #192).
- Pretend-fallback ports `bintree.py:1801-1808`; non-pretend drop ports `pkgindex = None` (`bintree.py:1809`).
- `TIMESTAMP` gate ports `bintree.py:1722-1732`; `VERSION` gate ports `_pkgindex_version_supported` (`bintree.py:2429-2437`, `_pkgindex_version = 0`, `bintree.py:547`) with the `!!! ... version is not supported: ...` warning (`bintree.py:1735-1744`).
- Newer-remote rule ports `not local_timestamp or int(local) < int(remote)` (`bintree.py:1739-1744`).
- Best-effort cache write ports `ensure_dirs` + `atomic_ofstream` (`bintree.py:1811-1818`): an unwritable cache dir is ignored ("that's alright"); only a write error on a writable dir warns, where Portage would re-raise -- portuale refreshes stay non-fatal per backlog #175.

## struct RefreshOutcome
- One binrepo of `refresh_binhost_indexes`: installs that repo's run index via `portage_repo::set_remote_binary_index_override` (keyed by the same `packages_dir` the resolver reads) and returns Portage's messages for the caller to print -- the `!!! [repo] ...` warning block for stderr, the `Local copy ...` note for stdout.

## fn edb_cache_packages_file
- Portage `bintree._populate_remote_repo`'s own cache file: `<EROOT>/var/cache/edb/binhost/<host>/<url-path>/Packages` (`bintree.py:1497-1504`). For `http(s)`/`ssh` that is exactly `BinRepo::packages_dir`; for `file://` it is the EROOT-side copy (Portage caches even local indexes: `host` is empty, so `file:///srv/pkgs` caches under `<EROOT>/var/cache/edb/binhost/srv/pkgs/Packages`).

## fn use_cached_note
- Ports the skip note (`bintree.py:1785-1789`).

## fn cache_dir_writable
- Ports Portage `os.access(dirname, W_OK)` (`bintree.py:1821`) without libc. Like `access(2)` this is a permission-bit check rather than a write attempt, so on a read-only filesystem with writable bits a failed write still warns (where Portage would re-raise -- portuale refreshes stay non-fatal per backlog #175).

## fn stamp_download_timestamp
- Ports `pkgindex.header["DOWNLOAD_TIMESTAMP"] = "%d" % time.time()` (`bintree.py:1806`).

## fn fetch_remote_index_text
- `file://` handling ports the `("Packages.gz", "Packages")` loop (`bintree.py:1595-1604`): `Packages.gz` first, a missing `.gz` falls through to the plain file, a corrupt `.gz` fails outright. Anything else goes over wget into temp files (never the cache itself), preferring a compressed index Portage serves (`Packages.gz`, then portuale's `Packages.zst` superset cut, then plain `Packages`). Every attempt runs quiet (`download_via_wget_quiet`) and adds `--server-response` so the captured transcript carries the response headers; the transcript is captured for message shaping and header parsing, never inherited onto stdout/stderr. It returns `FetchedRemoteIndex { text, last_modified }` (`Ok(None)` is a 304); `last_modified` comes from the final response's `Last-Modified` header (`last_modified_from_transcript` + `parse_http_date`), so an HTTP index without `TIMESTAMP` still has a remote timestamp (#1383, `bintree.py:1568-1575`).
- Corrupt-compressed-index behaviour: Portage's `gzip.BadGzipFile` subclasses `OSError` (verified against the stdlib), escaping the `("Packages.gz", "Packages")` loop straight to the outer `except OSError` (`bintree.py:1790-1809`).
- Prefers a compressed index when the binhost serves one, decompressing it into the plain cache file.

## fn last_modified_from_transcript / parse_http_date
- `last_modified_from_transcript` reads the last `Last-Modified:` line from a `wget --server-response` transcript (the final response wins after redirects) and parses it as an IMF-fixdate (`Sat, 26 Dec 2026 13:04:07 GMT`) to Unix seconds, the inverse of `http_date` (Portage `lib/portage/util/_urlopen.py::http_to_timestamp`, which uses `mktime_tz(parsedate_tz(...))`; #1383).
- `wget_status_lines` reads HTTP status lines from both the plain `awaiting response... <status>` transcript and the `--server-response` header block; `wget_http_error` and `is_not_modified` use the final status line so `-S` headers do not break either parser.

## fn wget_status_lines
- Extracts every `<code> <reason>` HTTP status line from a wget transcript: after `awaiting response...` when inline, or from a trimmed `HTTP/...` status line with `--server-response`. Empty reasons are ignored. Used by `wget_http_error` and `is_not_modified`; added for #1383.


## fn http_or_summary
- Prefers `str(HTTPError)` like Portage.

## struct RunMergePlanArgs::mode
- Backlog #197: the scheduler-display mode (background + Jobs visibility), computed once by the caller. A `--quiet` binary merge prints no leading blanks, exactly like Portage's background scheduler. Stated cut: Portage drives binary tasks through the same display (Portage `Scheduler._merge_exit` / `_do_merge_exit`, `Scheduler.py:1532-1560`), so a Portage `--quiet --verbose` (or `-jN`) binary merge shows `>>> Jobs:` lines while portuale shows none here -- unprobed against Portage, Jobs events for the mixed plan are a later slice.

## fn run_merge_plan
- Portage `emerge --getbinpkg <atom>` / `--getbinpkgonly <atom>` (no `--pretend`): merge every resolved entry (already in Portage dependency-first merge order), dispatching per entry on `entry.source` -- Portage `--getbinpkg`'s own "prefer a binary package, fall back to a source build" is entirely the resolver's job (it already stamped the right `source` on each `GraphEntry`); this just executes the plan. A `Binary` entry is downloaded (if remote) and merged (`merge_one_binary_entry` -> `ebuild_merge::merge_binpkg`, all four `pkg_*` hooks + same-slot replace); anything else is built + merged from source (`emerge_build::merge_one_source_entry` -> `ebuild_merge::run_merge`); `AlreadyInstalled` is a silent no-op either way. `--getbinpkgonly` (binary-only resolve, `usepkgonly`) simply never yields a non-`Binary` entry, so the same function serves both.
- #72 B3: a removal installs no binary. #1073: the merge-loop closure runs an `Uninstall` row through `emerge_build::run_uninstall_entry` before deriving a merge unit, so the mixed path unmerges soft-blocked packages and removable orphans at their place in the plan.
- Backlog #322: the vendored-runtime gate -- a hookless gpkg never spawns a shell, and one with hooks reports the same message at its first phase.
- `Scheduler._pkg_count` for this run (backlog #177).
- Backlog #197: Portage `Scheduler` owns one `JobStatusDisplay` per merge run.
- The director seam executes every unit through the source/binary engines (Portage `MergeListItem._start`'s own `type_name` routing).
- #1361: the binary arm calls `BinaryEngine::merge_entry(entry, progress)` with the original `GraphEntry` instead of `execute(&unit, &ctx)`: a `MergeUnit` does not carry `build_time`, which the remote lookup needs to choose the build the plan showed when two binhosts offer the same `BUILD_ID` (Portage `BinpkgFetcher` fetches the chosen instance from its own binrepo).
- `failed_install_pkg_msg` (#444): the merge-phase half of `failed_pkg_msg` -- `>>> Failed to install <cpv>[ to <root>][, Log file:]` plus the `>>>  '<log>'` tail (Portage `Scheduler._failed_pkg_msg` with `install`/`to`, the postinst-failure wording).
- `run_merge_plan` returns the merge-pass report (#444) so a source entry's postinst failure (reachable through the mixed plan) skips the world record downstream. Parity with Portage 3.0.83 (`EbuildMerge._merge_exit` returns before `Scheduler._world_atom`); #990 owner decision 2026-12-05 (capture `LLM/evidence/02.990/s0.md`).
- `^C`/`SIGTERM` guard (#980): installed at the top like `run_source_merge`, because every binary driver (`-K`, `-k`, `--getbinpkg`, a resumed binary list) reaches this function and its `Source` arm does not go through `run_source_merge`. The two installs cannot nest: `run_source_merge` never calls this function. The critical section itself is taken by `merge_after_install`/`merge_binpkg`; the guard is what makes a signal reach the watcher at all (Portage `Scheduler.py:1432-1438`, `sighandler`).

## fn merge_one_binary_entry
- Split (pure move) into `resolve_binpkg` and `verify_and_announce_binpkg`; the merge options, log paths, `merge_binpkg` call and completion/failure tails stay inline.
- Writes the same `>>> emerge (X of Y) CAT/PF to ROOT/` and
  `::: completed emerge …` `emerge.log` lines as the source paths through
  `emerge_build::emerge_log` (`emerge_build/emerge_log.md`).
- The per-package line ports `MergeListItem._start`'s binary-entry line (backlog #177): this is the `>>> Merging binary package ...` line's shape.
- Only a `$PKGDIR` file on disk or a *remote* entry (`entry.remote_binary`, set by the resolver for a binhost-sourced candidate) may produce a file here. A resumed entry always lands with `remote_binary: false` (`resume_entry` records only `cat/pkg-ver`, so "was this fetched remotely" is not re-derived) -- and Portage replays a resumed binary against its local bintree, matched by the recorded `mtimedb["resume"]["binpkgs"]` build metadata, never by re-hitting the binhost. A resumed binary never downloaded therefore fails here (Portage: `PackageNotFound`, "An expected package is not available") instead of silently fetching a possibly-different file. Same for a fresh local-`$PKGDIR` entry: its fetch already happened, so a missing file is an error, not a refetch.
- `gpkg.__init__(verify_signature=...)`: a repo fetched from a configured binrepo uses that repo's own policy, not the bare `FEATURES` default (backlog #43). `None` for a local `$PKGDIR` file, which has no binrepo and keeps `merge_options.gpg_verify`.
- The H3 remote-lookup seam (`RemoteBinhostIndex`) goes through the director's `BinpkgIndex` seam and scans the configured binrepos in order exactly like `portage_repo::find_remote_binpkg` did -- the record travels with the owning binrepo's section name, which is how the download recovers its `sync-uri` and `verify-signature` policy.
- Missing-file arm ports `_emerge/BinpkgVerifier._start`'s `os.stat` failure arm (backlog #187): Portage's scheduler prints the `>>> Emerging` line before the verifier runs; output goes to stdout AND the package `build.log` (Portage `SchedulerInterface.output(msg, log_path)` appends to both); `local_index_lists_cpv` is Portage's own branch condition (`bintree.dbapi.cpv_exists`, `BinpkgVerifier.py:48`).
- Digest arm ports `_emerge/Binpkg.py` + `BinpkgVerifier` (backlog #174): Portage `bintree._get_digests` reads the index, never the re-scanned file; the honoured digest list is fixed (see `binpkg::verify_binpkg_against_index`); the mismatch renames the file to `._checksum_failure_.<rand>` (Portage `_checksum_failure_temp_file`) and fails with Portage's `Scheduler._failed_pkg_msg(..., "emerge", "for")` shape (the `, Log file:` suffix and `>>>  '<log>'` line appear because the just-written `build.log` is non-empty, Portage `_locate_failure_log`); a record without `SIZE` verifies nothing either (Portage's own `if "size" not in digests: return OK`); remote downloads were already checked against the remote record (Portage `_get_digests` prefers the remote metadata too). Portage prints nothing else for this failure: no resume-list notice (Portage's notices -- `actions.py:348,363`, `Scheduler.py:2493` -- fire only for resolution-time `UnsatisfiedResumeDep` / `PackageNotFound`, never for a merge-time package failure, and the end-of-run failed-packages summary only for `> 1` failure or `--keep-going`) and no `emerge: ...` line (a merge failure exits via `FAILURE`, not the action error path).
- `Binpkg._start` runs `prepare_build_dirs` + `clean_log` before `BinpkgVerifier`, and `_digest_exception` appends the block to the fresh `PORTAGE_LOG_FILE`: the log holds exactly this block. `build_log_path` is that same `${PORTAGE_BUILDDIR}/temp/build.log` (plus Portage's `PORTAGE_LOGDIR`/compress naming).
- The between-line ports `PackageMerge._start`'s per-package line (backlog #177): the binpkg is located/fetched above (Portage's `Binpkg` chain), the vdb merge runs below (Portage's `EbuildMerge` chain).
- Backlog #333: Portage's per-task `config.reload()` refreshes the protect lists its `dblink` reads (`emerge_build::reloaded_config_protect`).
- The completed line ports `PackageMerge._install_exit`'s per-package line (backlog #177): `Completed (N of M) cpv::repo`.

## fn print_user_patch_table (#542)
- Called between the foreground `>>> Extracting info` and `>>> Extracting <cpv>` lines: reads the archive's `user_patch.digests` member (`.gpkg.tar` vs xpak dispatch like `from_binpkg`), compares the local set (`UserPatchSet::has` + `digest` over the entry's category/package/version/slot) against the archive's lowercased `USER_PATCHES`, prints the table (stdout, `INFORM`) and warnings (stderr, `WARN`) with the shared progress colorizer (plain off a terminal, like every other merge line). Silent when the member is absent or the archive unreadable (the merge fails just below with its own error). Background mode prints nothing here (like the other foreground lines); the build log keeps only the extract header (accepted narrowing, same as the rest of the foreground merge text).

## fn run_mixed_pretend_pass / pretend_one_mixed_entry (#544)

Superseded by `emerge_build/pretend_pass.md` (#577): the mixed pass is
the shared generic pass over `MixedPretendEntry` now, and the old
`entries.len().max(1)` became the `--jobs` clamp. The contract below is
unchanged: source entries via the scheduler helper, local binaries via
`pretend_binary_entry` on a cloned options, remote binaries fetched and
verified up front like Portage (the #579 port). Pre-#577 shape kept for provenance:
unified parallel pass (threads + merge-list-order replay, same shape as
`run_pretend_pass`) over `pretend_needs_run` entries; failures abort via
`Ledger`/`finish` before any merge; on success the merges run on a
cloned `merge_options` with `skip_pretend: true` (source engine flag +
binary hook flag), so no pretend runs twice. The pass's `max_jobs` clamp
and the `>>> Running pre-merge checks for <cpv>` line (Portage's
`_status_msg("Running pre-merge checks for ...")`) moved with the pass;
see `emerge_build/pretend_pass.md`.
- Pins: `mixed_pretend_pass_replays_binary_and_source_in_merge_list_order` (local `.tbz2` + ebuild, both ran, no vdb written), `mixed_pretend_pass_binary_failure_aborts_before_anything_merges` (forced hook death aborts the pass).

## remote-binary pretend (#579, ported 2026-10-27)
- Portage fetches and verifies a remote binary *inside* the pretend pass
  (`lib/_emerge/Scheduler.py:1147-1180`: `download_required` starts a
  `BinpkgFetcher` and then a `BinpkgVerifier`; the metadata is unpacked to
  `build-info` before the `pretend` phase), so a remote binary pretends up
  front, in merge-list order, like every other package. portuale now does
  the same: `binary_entry_needs_pretend` gates a remote entry on its
  **remote index record** (`DEFINED_PHASES`, as Portage's `_pkg_needs_pretend`
  reads `x.metadata`); the pass fetches and verifies it
  (`fetch_remote_binpkg_for_pretend`), unpacks `build-info` and runs the
  pretend (`pretend_binary_entry_from_path`); the merge reuses the fetched
  file (no second download). A verify failure in the pass ends it with
  Portage's verify-failure block (`Scheduler.py:1206-1212`: `finish(verifier.returncode)`
  returns before the metadata step): no `build-info`, no pretend phase, no
  merge, no second download. Order and both failure shapes pinned live
  against Portage 3.0.83 with a `file://` binhost (`t6/portage-ok`,
  `t6/portage-fail-pretend`, `t6/portage-bad-digest`).
- Buffering follows #577: at one job the staged log replays status, then
  the fetch's verify line (or the failure block with its tail), then the
  hook output -- Portage's unbuffered order. Above one job the blocks
  replay in merge-list order at the end, like the rest of the pass.
- `fetchonly`'s existing `if dest.is_file()` reuse trusts the file without
  re-verifying; the pass and merge reuse here re-verify (cheap, and a
  corrupt leftover falls back to a fresh download).

## fn index_record_needs_pretend
- The shared EAPI/`DEFINED_PHASES` gate for the local stanza and the remote
  index record alike: EAPI 4+ with `pretend` in `DEFINED_PHASES`, read from
  the record, never the file -- like Portage's `_pkg_needs_pretend` reading
  `x.metadata` (`Scheduler.py:938-944`).

## fn fetch_remote_binpkg_for_pretend
- The pass-side fetch+verify, reusing an already-verified destination file
  (the merge finds the same file, so nothing is fetched twice). A record
  without `SIZE` and a checksum is refused after the download with
  `missing_digests_block`, like `download_and_verify`'s
  `MissingDigests` arm; a mismatch renames via `checksum_failure_rename`
  and fails with `digest_failure_block`, like the merge-time local branch.
  Both print Portage's block plus the `>>> Failed to emerge` tail (no
  `, Log file`: the pass has no build log, as in the S0 capture) into the
  staging capture, ahead of any hook output, and return the silent
  `binpkg_digest_failure` sentinel the pass reports without a second tail.
- Takes the same destination lock as `download_and_verify` and holds it
  across the reuse check, fetch, verify and rename, so the pass and the
  merge never race one file: the merge waits, then reuses the verified
  file instead of downloading it again.
- A read-only download directory cannot host the lock file yet admits no
  concurrent writer either, so a lock that fails with `EACCES` falls back
  to lock-free reuse of an already-verified final (and only then: the
  errno is matched, so a genuinely broken lock still surfaces; the lock
  error is a `String`, hence the errno marker rather than a typed error).
- Backlog #1362 (2026-12-26): downloads with `target.dest_dir == pkgdir`
  write their `Packages` stanza via `record_downloaded_binpkg_index` on
  both the fresh-rename path and the locked `verified_final()` reuse path,
  and pass `dest_rel: &target.rel` to `fetch_binpkg_bytes` so the fetch
  lands at the allocated `target.dest`. The read-only `EACCES` fallback is
  untouched (it writes nothing). GPG is still checked at merge time only
  (`merge_one_binary_entry`), never in the pretend pass.

## fn remote_binpkg_target
- The download target shared by the pass and the merge (owning binrepo,
  index record, download directory + destination): one lookup, so the two
  can never disagree about where the file lands. The errors stay the
  merge's own missing-file texts.
- Backlog #1362: new field `rel` holds the local relative path of `dest`
  under `dest_dir` (allocated by `allocated_download_rel` away from an
  existing different local build when `dest_dir == pkgdir`; equal to the
  index `PATH` or default `<cat>/<pf>.tbz2` otherwise). `record` keeps the
  unmodified remote index record, so the fetch URL is still `<sync_uri>/<record PATH>`.

## fn fetch_binpkg_bytes
- The fetch half split out of `download_and_verify`: copy/wget to
  `<dest>.partial` with resume. Verification, the missing-digests guard
  and the rename stay with each caller (the merge flattens mismatches to
  one line; the pass prints the block). A failed transfer keeps a non-empty
  `.partial` (the transport removes only an empty one), so the next run can
  resume it; a verification failure renames the `.partial` to
  `._checksum_failure_.<rand>` rather than leaving it at the real name.
- Backlog #1362: `FetchBinpkgBytesArgs` gained `dest_rel`. `rel` is now only
  the URL path (`<sync_uri>/<rel>`), while `final_dest` is `dest_dir.join(dest_rel)`
  and `.partial` sits beside it. Before the split, when `dest_rel == rel` it
  downloaded to `<dest_dir>/<rel>.partial` exactly as the doc comment said.
  Only two callers exist, both in `emerge_getbinpkg.rs` (`download_and_verify`
  via `fetch_verify_and_place`, and `fetch_remote_binpkg_for_pretend`).

## fn missing_binpkg_block
- Portage `_emerge/BinpkgVerifier._start`'s `os.stat` ENOENT text (`BinpkgVerifier.py:40-60`, backlog #187), as one block (each line `\n`-terminated, no surrounding blanks -- the bed oracle's bytes): the stale-index arm when the cpv is still in the `<pkgdir>/Packages` index (the file was removed without refreshing it), else Portage's `!!! Fetching Binary failed` arm. Pure shaper, for tests and the `build.log` write alike.

## fn local_index_record
- Reads `portage_repo::cached_packages_index`, which parses `<pkgdir>/Packages` once per file `(ino, size, mtime_ns)` and reparses after a rewrite (Portage `bintree._local_pkgindex_metadata`, 3.0.84).
- The `<pkgdir>/Packages` index record vouching for a local binpkg merge (Portage `bintree._get_digests`' own index read, backlog #174): the stanza whose `CPV` is `<category>/<package>-<version>`. With several (multi-instance `BUILD_ID`s), the `BUILD_ID` picks -- else the stanza whose `PATH` basename is the located file's own name, so a moved file still verifies against its own record. `None` when no stanza vouches (the file was synthesized at scan from its own bytes). A record without `SIZE` still returns here -- Portage's "verifies nothing without one" (`BinpkgVerifier._start`'s early OK) lives in `verify_binpkg_against_index`, not in the lookup.

## fn checksum_filter_from_config
- Removed (it only forwarded): callers use `crate::fetch::checksum_filter_from_config`. It reads `PORTAGE_CHECKSUM_FILTER` from the process env first, then `config.other_vars` (backlog #436d), so distfile and binpkg verification share the lookup.

## fn apply_checksum_filter
- Moved to `portage_fetch::apply_checksum_filter` (`portage-fetch` crate, shared with distfile fetch); `portage-binpkg`'s `selected_digest_names` calls it. Ports `portage.checksum._hash_filter` / `_apply_hash_filter`.

## fn verified_digest_names_filtered
- Ports `BinpkgVerifier._start` / `_display_success`: uppercase hash names present in the index record (filtered by `PORTAGE_CHECKSUM_FILTER`) plus `size`, ASCII-sorted (`MD5 SHA1 size`); `None` without a parseable `SIZE` (backlog #428, #436d).

## fn download_and_verify
- Portage `bintree.gettbz2` / `_get_digests` + `digestCheck` (#578 rewrote the digest half): uses per-binrepo `fetchcommand`/`resumecommand` when set in `binrepos.conf` (backlog #436a), else `FETCHCOMMAND`/`RESUMECOMMAND` from config (backlog #428). After the missing-digests guard, the `.partial` is verified by the shared `verify_binpkg_against_index` -- `SIZE` first, then every digest the record carries that survives `PORTAGE_CHECKSUM_FILTER` (previously MD5/SHA1 only, untrimmed-`u64` size). A mismatch renames the `.partial` with `checksum_failure_rename` to `<partial>._checksum_failure_.<rand>` (Portage `_emerge/BinpkgVerifier._digest_exception` / `fetch.py::_checksum_failure_temp_file`, leaving the failed file as evidence and never under the real name) and fails, keeping the established (Portage-divergent) one-line text with the renamed path appended: `downloaded size {got} != index SIZE {expected} (file renamed to '<renamed>')` for size, `{ALGO} mismatch (index {expected}, got {got}) (file renamed to '<renamed>')` for hashes (pinned in pmtest `test_mrg_remote_keep_going_*` and the Rust tests). A record without both `SIZE` and a checksum is refused first (see `enum DownloadError`, backlog #501).
- The destination lock (`.{basename}.portage_lockfile` from `crate::portage_lock`) is held across fetch, verify and rename, so two runs that land the same file -- two `mrg` hosts sharing one `PKGDIR`, or the pretend pass and the merge -- serialize instead of racing a half-written `.partial` or deleting the winner's bytes. Under the lock a final file that still verifies against the record is reused and the download is skipped; a non-verifying final falls through to the unchanged fetch flow (so the `.partial` resume and every pinned leftover shape stay byte-identical). Portage's `BinpkgFetcher` holds the same distlock around the allocated path (`_emerge/BinpkgFetcher.py:77-79`).
- Backlog #1362 (2026-12-26): when `pkgdir` (the download directory, which
  callers pass as `binrepo_download_dir(...)`) is `$PKGDIR` (`config.pkgdir`,
  non-empty), the destination is `allocated_download_rel` (never a different
  local build's path) and the landed file is recorded in `$PKGDIR/Packages`
  via `record_pkgdir_download` on both reuse and fresh download. A separate
  `location` cache dir (`dest_dir != $PKGDIR`) is unchanged: no `Packages`
  write there (backlog #428 b428 captures) and no renaming. `DownloadAndVerifyArgs`
  fields are unchanged so `emerge_build/fetchonly.rs` and `remote/plan.rs`
  callers compile untouched. `download_and_verify` now shrinks to ~45 lines:
  lock + reuse check + `fetch_verify_and_place` (extracted fetch, `MissingDigests`
  and digest-verify/rename block, verbatim messages) + `record_pkgdir_download`.
  Pins: pmtest `test_1362_download_never_overwrites_local.py`.
- #1393: after a fetch or reuse and before `record_pkgdir_download`, `sync_binpkg_timestamp` sets the file's mtime to the record `MTIME`/`_mtime_` (Portage `BinpkgFetcher.sync_timestamp`, `lib/_emerge/BinpkgFetcher.py:250-264`), best-effort like Portage's `OSError` swallow; the `$PKGDIR` stanza recorded after it carries the same mtime. Without it a `file://` copy or a server without `Last-Modified` would keep the download time and the next plan's `remote_binpkg_download_required` would count `SIZE` again.

## fn sync_binpkg_timestamp
- Sets `path`'s mtime to the record's `MTIME` (or `_mtime_`) when parseable and non-negative; ignores a missing record key or an unwritable file. Ports Portage's `BinpkgFetcher.sync_timestamp` (#1393). Unit pin: `sync_binpkg_timestamp_sets_the_index_mtime`.

## enum DownloadError
- `MissingDigests { partial }` is the remote-record refusal (backlog #501): `download_and_verify` fetches into `<file>.partial` first, then refuses a record without a parseable `SIZE` *and* a checksum key (`index_has_size_and_checksum`), leaving the `.partial` in place. Portage: `BinpkgVerifier._start` runs after the download, so the fetch is attempted (oracle `LLM/evidence/2026-10-23-500-501/`, casts `s2-hb-*`: GET of the gpkg is logged, then rc 1). Callers: the merge path prints the block and the `>>> Failed to emerge` tail; `--fetchonly` prints the block; `remote/plan.rs` uses the one-line `Display` text (its output shape is not pinned against Portage).

## fn report_digest_failure
- Shared by the local-digest and the missing-digest refusals. The local branch also writes the block to `build.log` and names the log in the tail; the remote refusal has no log (`has_log: false`): Portage's `PORTAGE_LOG_FILE` is not set when the verifier refuses a freshly fetched binary (oracle: empty `PORTAGE_TMPDIR/portage`, tail `>>> Failed to emerge <cpv> for <ROOT>/` with no `, Log file:`). Known older difference, not touched: Portage prints ROOT with a trailing slash, portuale echoes the string it got.

## fn failed_pkg_msg
- Ports Portage `Scheduler._failed_pkg_msg(pkg, "emerge", "for")` (`Scheduler.py:2366-2381`, backlog #174): each `_status_msg` emits its own leading blank line, then `>>> <msg>`; the log line carries Portage's own leading space (`f" '{log}'"`). Each `_status_msg` writes its own leading blank line first (`writemsg_level("\n")` before `displayMessage`), and the `>>> ` prefix is `JobStatusDisplay._format_msg`; the ` for <root>` suffix appears when `ROOT != "/"` (Portage `pkg.root_config.settings["ROOT"]`).
- Backlog #574: the suffix renders through `portage_repo::root_with_trailing_slash`, like the #566 progress family. Portage builds the suffix from `pkg.root` (`Scheduler.py:2587-2599`), and `Package.root` is `root_config.root` (`Package.py:124`), which `set_root_override` normalises to exactly one trailing slash (`LocationsManager.py:383-386`). The `ROOT == "/"` branch stays: the helper returns `/` for `/`, and an unconditional suffix would print `for /`. `failed_install_pkg_msg` (the `to` half) and the interactive notice (`Scheduler.py:521-525`) got the same fix in the same slice.

## fn local_index_lists_cpv
- Reads the same `portage_repo::cached_packages_index` cache as `local_index_record`.
- A `BUILD_ID` matching nothing still leaves the plain `CPV` hit: Portage's `cpv_exists` passes a plain string, which `_instance_key_multi_instance` resolves to the latest instance (`virtual.py:53-68`) -- any surviving instance keeps it true.

## fn local_binpkg_of
- Backlog #1070 bug A (2026-12-20): the `$PKGDIR` file for a planned binary entry, used by `binary_entry_needs_pretend`, the pretend pass and `merge_one_binary_entry`. A binhost entry (`remote_binary`) gets none: `list_remote_binary_candidates` only keeps a remote instance the local index does not hold, so a local file with the same version and `BUILD_ID` is another build (another `BUILD_TIME`). Before, `resolve_local_binpkg` matched by version and `BUILD_ID` and the merge would have installed the local stale `libfido2-1.17.0-2.gpkg.tar` (`openssl:0/3=`) for the chosen binhost build 2 (`openssl:0/4=`). The remote file is downloaded (or reused when the binrepo download dir already has it verified, `remote_binpkg_target`). Resumed entries keep `remote_binary: false` and still use the local file. Unit pin: `a_remote_entry_does_not_take_the_local_file_with_its_build_id`.

## fn resolve_local_binpkg
- Ports the two naming contracts (Portage `bintree.getname` / `_allocate_filename` vs `_allocate_filename_multi`): single-instance `<pkgdir>/<cat>/<pf>.{tbz2,gpkg.tar}`; `FEATURES=binpkg-multi-instance` `<pkgdir>/<cat>/<pn>/<pf>-<build_id>.{xpak,gpkg.tar}`. Without a `build_id` the `<pn>/` subdir is still scanned for a `<pf>-<id>` file (an older index with no `BUILD_ID` field), preferring the highest `<id>`.

## tests
- `serve`/`serve_with_status`: loopback HTTP stubs. `serve` serves each `routes` entry (`"/path" -> body`) over plain HTTP on `127.0.0.1`, one response per connection, for `requests` connections total -- enough for the `Packages` fetch + N binpkg fetches a `--getbinpkg` run makes (each `wget` uses its own `Connection: close`). `serve_with_status` takes an explicit status line per route (`"/path" -> ("500 Internal Server Error", body)`), for the fault-injection refresh tests -- unlisted paths still 404.
- `packages_index` helper stamps both headers Portage gates on.
- `resolve_local_binpkg_finds_the_multi_instance_layout`: the `noto-20260901-1.gpkg.tar` layout `resolve_local_binpkg` used to miss entirely; exact `build_id`, no-`build_id` subdir scan, highest wins.
- `merge_one_binary_entry_fails_a_truncated_index_vouched_binpkg_at_merge`: backlog #174, end to end -- Portage `emerge --oneshot --usepkgonly l32/faultpkg` with the gpkg truncated to half selects the binary and fails at merge with `!!! Digest verification failed:` (`Failed on size verification`, `Got`/`Expected`), `>>> Failed to emerge <cpv> for <root>, Log file:` + `>>>  '<log>'` (Portage `Scheduler._failed_pkg_msg`) -- rc 1 with a clean root (no vdb entry, no installed file; merge fails before unpacking). `>>>` lines to stdout (pinned by the pmtest contract test). Scan half: the truncated file is accepted on the index's word (no `!!! Invalid binary package`). `SchedulerInterface.output(msg, log_path)` lands the block in `build.log` too, non-empty so Portage `_locate_failure_log` reports it.
- `merge_one_binary_entry_aborts_a_stale_index_binary_like_portage`: backlog #187, the bed's F3a shape (`l32/faultpkg` removed from `$PKGDIR`, stanza kept -- the bed's `$nopkg` after `find -delete`). Portage selects the indexed binary (trusted index, `bintree._populate_local(reindex=False)`); `BinpkgVerifier._start` stats the missing file, finds the cpv still in the dbapi (`cpv_exists`), prints the stale-index pair to stdout AND `build.log` (byte for byte Portage's `BinpkgVerifier.py:50-51` text), followed by the `>>> Failed to emerge ...` tail (byte-pinned by `failed_pkg_msg_matches_portage_failed_pkg_msg_bytes`; `>>>` lines pinned by the pmtest contract test). Scan half: the removed file's stanza rejoins the pool. Portuale used to fail here with its own `no binpkg file under ...` error.
- `merge_one_binary_entry_reports_fetching_failed_without_an_index_stanza`: backlog #187, Portage's other `BinpkgVerifier._start` ENOENT arm (`BinpkgVerifier.py:57`) -- cpv NOT in the index (`cpv_exists` false).
- `failed_pkg_msg_matches_portage_failed_pkg_msg_bytes`: ports `Scheduler._failed_pkg_msg(..., "emerge", "for")` (`Scheduler.py:2366`); each `_status_msg` emits its own leading blank line, then `>>> <msg>`; the log line carries Portage's own leading space (`f" '{log}'"`); ` for <root>` only when `ROOT != "/"`. The bed oracle's tail is the `ROOT == "/"` row, byte for byte. Only a lone failure is silent: a `--keep-going` combined message keeps the normal tail.
- `test_gpg_home`: a writable copy of Portage's committed GnuPG test keyring (see `binpkg.rs`'s `test_gpg_home`); `gpg` refuses a homedir it doesn't own outright, so the committed tree itself is never used directly.
- `merge_binpkg_rejects_a_tampered_signed_gpkg`: flip a byte via unpack-mutate-repack (tar framing stays parseable); must fail on the detached `.sig` before unpacking. Lists the prefix's files, not the prefix dir: a `<prefix>/` directory member would be refused by Portage's one-level structure check (backlog #58 S5).
- `merge_binpkg_installs_a_real_tbz2_into_the_vdb`: the saved env + ebuild are kept in the vdb (Portage does; portuale needs them for pkg_preinst/pkg_postinst); this fixture's DEFINED_PHASES is `install` only, so no hook ran. Portage `_consolidate_to_metadata_file`: the vdb entry carries a consolidated `metadata` file -- `#format=1` header, sorted `KEY=value` lines, `#dir_mtime=` last and matching the entry dir's own `st_mtime_ns` (Portage's reader rejects a stale value, which is what broke `emerge -C`).
- `merge_binpkg_gpkg_strips_the_image_prefix_and_records_binpkgmd5_and_metadata`: regression for the broken `/var/db/pkg/<cat>/<pf>` a gpkg merge used to write (`/image`-prefixed CONTENTS, no BINPKGMD5, no consolidated metadata -- blocking `emerge -C` in Portage and portuale). BINPKGMD5 = md5 of the whole binpkg file (Portage `_emerge/Binpkg._start_task`).
- `merge_binpkg_collision_protect_aborts_when_another_package_owns_the_file`: Portage `dblink.merge()`'s `_collision_protect`, now shared with the source `merge_after_install`. A pre-existing vdb entry owns `/usr/share/packagepkg/hello.txt`; `FEATURES=collision-protect` must abort the binpkg merge rather than overwrite it.
- `merge_binpkg_runs_pkg_preinst_and_pkg_postinst_from_the_saved_env`: the fixture's `pkg_preinst` `die`s if the payload is merged and `pkg_postinst` `die`s if not -- proving the genuine treewalk() ordering (preinst before the copy, postinst after).
- `merge_binpkg_runs_pkg_pretend_before_pkg_setup`: ports Portage `Scheduler._run_pkg_pretend`, which runs `pkg_pretend` for a binary package too.
- `merge_binpkg_regenerates_a_curated_merge_time_vdb_environment`: backlog L1-c -- Portage `dblink.treewalk` regenerates the vdb `environment.bz2` from the live merge-time environment (`PORTAGE_UPDATE_ENV` around the `postinst` phase). The brush-wrapper's `___`-prefixed locals must not leak. Backlog L1-f: the phase env is filtered to Portage's `environ_whitelist` (`cargo test` always sets `CARGO_MANIFEST_DIR`, proving the filter).
- `merge_binpkg_filters_non_whitelisted_build_env_from_the_vdb_environment`: ports `config.environ()`'s `filter_calling_env` (L3 finding: the L2 set control leg leaked `PORTAGE_RUNNING_ROOT` / `L1_SKIP_PORTAGE_UPGRADE` / `GNUMAKEFLAGS`).
- `merge_binpkg_replace_runs_the_replaced_versions_pkg_prerm_and_pkg_postrm`: prerm+postrm run from 1.0's own vdb-stored environment.bz2, inside treewalk()'s replace loop.
- `download_and_verify_fetches_then_size_and_md5_checks`: committed fixture .tbz2 digests (`md5sum`/`sha1sum`, not invented); Portage `digestCheck` verifies every digest present, not just MD5.
- `refresh_binhost_indexes_warns_immediately_on_a_corrupt_packages_gz`: review fix (backlog #175) -- pre-fix the cache would hold the plain body (fallback tried); post-fix no cache file is left at all.
- `refresh_warns_with_the_untrimmed_sync_uri_but_fetches_stripped_urls`: review fix (backlog #175) -- unstripped doubleslash paths would 404 with a wget summary instead.
- `wget_http_error_recovers_urllibs_http_error_shape`: Portage `str(urllib.error.HTTPError(url, 500, "Internal Server Error", ...))` is `"HTTP Error 500: Internal Server Error"` (verified against the stdlib, not invented). wget's own `awaiting response... 500 Internal Server Error` line carries the server's status line verbatim, so the shaped detail is byte-identical -- the transcript is a live `wget` capture against the bed's own 500 stub shape (2026-09-27 capture bytes), not hand-written.
- `hide_binhost_passwd_masks_only_a_userinfo_password`: Portage `fetch.py::_hide_url_passwd` (`fetch.py:73-74`); `[^@\s]+` cannot span a space; a `/` inside the user is still masked: Portage's `[^:\s]+` allows it.
- `parse_http_date_is_the_inverse_of_http_date`, `last_modified_from_transcript_reads_the_final_response_header`, `wget_http_error_and_304_read_server_response_headers`, `refresh_accepts_a_remote_index_with_last_modified_and_no_timestamp`: #1383, the `--server-response` transcript helpers and the Last-Modified fallback when the index lacks `TIMESTAMP`.
- `sync_binpkg_timestamp_sets_the_index_mtime`: #1393, both `MTIME` and `_mtime_` spellings are applied and a missing key leaves the file untouched.
- `binhost_fetch_warning_matches_portages_two_line_shape`: Portage `bintree.py:1793-1798` for the bed's F3 stub (repo `l32-500`, every GET/HEAD 500).
- `refresh_binhost_indexes_warns_and_continues_on_a_500ing_binhost`: backlog #175 -- returns nothing now; stderr not capturable from a unit test, but the run log shows the pair and no wget transcript.
- `file_binhost_unwritable_cache_case` (backlog #192): no `create_dir_all` before fetching, in `--pretend` exactly like in a non-pretend merge; a `file://` binhost goes through the same cache machinery (Portage caches even local indexes).
- `refresh_pretend_failure_falls_back_to_the_stale_cache` (backlog #192): Portage `--pretend` keeps the stale copy with `[name] Local copy of unavailable remote index will be used due to --pretend` (`bintree.py:1801-1808`); a failed refresh never rewrites the cache.
- `refresh_real_merge_failure_drops_the_stale_cache` (backlog #192): `pkgindex = None` (`bintree.py:1809`).
- `refresh_within_ttl_uses_the_cache_without_fetching`: `DOWNLOAD_TIMESTAMP + TTL` freshness (`bintree.py:1535-1545`); zero expected connections (any fetch would hang the stub); a TTL hit rewrites nothing.
- `refresh_promotes_a_newer_remote_index_over_a_stale_cache`: `int(local) < int(remote)` (`bintree.py:1739-1744`); promotion stamps `DOWNLOAD_TIMESTAMP` like Portage (`bintree.py:1806`); gz + zst 404 then plain = 3 connections.
- `refresh_keeps_a_newer_cache_over_a_stale_remote_index`: the mirror arm, no rewrite (`bintree.py:1739-1744`).
- `refresh_frozen_repo_uses_the_cache_without_fetching`: `UseCachedCopyOfRemoteIndex("frozen")` (`bintree.py:1528-1533`).
- `timestamp_or_version_drop_case` (backlog #192 fix round): drops with `pkgindex = None`, so even a stale cache contributes nothing; a `file://` binhost serves `remote_body`; the seeded stale cache proves suppression, not resurrection; a dropped index never rewrites the cache.
- `run_merge_plan_*`: refresh tries Packages.gz + Packages.zst (both 404) before plain Packages, then the binpkg download = 4 connections; a failed refresh warns and resolves against the local pool (backlog #175); packagepkg-0.9 owns a soon-orphaned file; the mixed plan covers one `Binary` + one `Source` entry in one pass.
- `merge_one_binary_entry_never_refetches_for_a_non_remote_entry`: the `file://` binhost serves a genuine fixture binary, so pre-fix code downloads it into `$PKGDIR` and merges successfully -- post-fix the pkgdir stays empty and the error names the local dir. Never portuale's old `no binpkg file under ...` text; nothing may be downloaded into `$PKGDIR`.

## fn binrepo_download_dir
Backlog #428. Moved to `crates/portage-repo/src/binary_index.rs` (re-exported here for the existing callers): Portage `BinRepoConfigLoader` (`lib/portage/binrepo/config.py:157-162`) gives a `location`-less binrepo `<EPREFIX>/var/cache/binhost/<name>` only when `PORTAGE_BINHOST` is unset; this port does the same, with `EPREFIX` = `PORTAGE_OVERRIDE_EPREFIX` (Portage `lib/portage/const.py`, else empty, so `ROOT` plays no part; tests set the override to their root so they never write to the host) -- #436(b). Both `merge_one_binary_entry` and fetch-only use it, so the two paths agree. `Binpkg._verifier_exit` only renames `.partial` there, and no `Packages` index is written into a `location` other than `$PKGDIR` (b428 captures).

## fn verified_digest_names
Backlog #428. `bintree._get_digests` keys checksums uppercase and `size` lowercase; `BinpkgVerifier._display_success` prints `sorted(digests)`, so `MD5 SHA1 size`. Nothing is verified or printed without a parseable `SIZE` (`BinpkgVerifier._start`).

## fn merge_one_binary_entry (#459)
- A postinst-failed binary merge prints `>>> Completed` and returns the shared `postinst_failed_error` marker (like `merge_one_source_entry`), so the loop skips the world record, keeps the resume entry, and merges dependents in a resumed pass. Nothing is recorded in `world`, as Portage 3.0.83 does (`EbuildMerge._merge_exit` returns before `Scheduler._world_atom`; #990 owner decision 2026-12-05, capture `LLM/evidence/02.990/s0.md`). `per_entry.log_file` is set only in background mode (hooks capture to the build log); in the foreground they inherit the terminal like the source serial path. Ground truth: `LLM/evidence/2026-10-21-f459/`.

## fn binrepo_gpkg_only
Backlog #511. Portage 3.0.83's per-binrepo `gpkg_only` (`bintree._populate_remote`, `7e2dcd0bd`): `binpkg-request-signature in FEATURES or repo.verify_signature`. The per-repo (not global-any) derivation is the 3.0.83 change; pre-3.0.83 it was global. An absent `verify-signature` key counts as true via the shipped global `[DEFAULT]` (see `binrepo.md`).

## fn apply_gpkg_only
Backlog #511. Runs after the exclude/include filter, like Portage's populate order (`_populate_remote_repo`: exclude/include, then the local-override `cpv_exists` skip, then `gpkg_only`). A `.gpkg.tar` `PATH` is kept; `.tbz2`/`.xpak` (`SUPPORTED_XPAK_EXTENSIONS`) dropped with the once-per-repo ignored warning (`78607215e` text, `remote_base_uri` = the index's `URI` header else the base URL, unmasked like Portage); any other (unknown or absent, read as `''`) `PATH` dropped with one `Unsupported binary package format from '…'` line each (Portage `get_binpkg_format(..., remote=True)` raising `InvalidBinaryPackageFormat`). Colour from Portage's `colorize("WARN", …)` is not modelled (plain like the other binhost warnings). Backlog #536: the refresh-level `seen` set (threaded through `refresh_one_binrepo` in descending-priority order) drops an instance a higher-priority repo already injected before the `gpkg_only` check, so neither warning fires for it; only injected entries populate the set, so a dropped entry never shadows the same instance below (the reqsig `s511ox` pair warns twice). The key mirrors `dbapi._instance_key` under multi-instance (`CPV`, `BUILD_ID`, `SIZE`, `BUILD_TIME`; no `MTIME` in the index). Residue #538: the local `_populate_local` `gpkg_only` (from `FEATURES` only) is not modelled.

## fn refresh_binhost_indexes (processing order)
Backlog #511. The loop runs `binrepos.iter().rev()`: Portage processes `reversed(...)` over the ascending config (descending priority), so every per-repo message (fetch warnings, the exclude/include conflict warnings, `Local copy …` notes, `gpkg_only` warnings) prints highest-priority first. Backlog #536: the same descending pass carries the inter-repo `seen` set, so an overlapping CPV resolves from the higher-priority repo's record (the lower repo's override index never receives it).

## tests (gpkg_only)
- `binrepo_gpkg_only_follows_request_signature_or_verify_signature`: the derivation truth table.
- `apply_gpkg_only_keeps_gpkg_warns_once_for_xpak_and_per_unknown_path`: exact warning strings, grounded on `LLM/evidence/2026-10-23-511/captures/01-sig-gpkg.portage.err`.
- `refresh_binhost_indexes_applies_gpkg_only_per_binrepo`: two `file://` repos end to end (verifying drops xpak, plain keeps, request-signature filters the plain one).
- `remote_instance_key_groups_by_instance_not_path` (#536): same `CPV`+`BUILD_ID` share one key across `PATH`s; a different `BUILD_ID` is a different key.
- pmtest `test_536_overlap_*` (4): higher-priority gpkg/xpak shadows the lower copy silently; dropped entries do not shadow (reqsig pair warns twice, rc 1).
- The three `verify_signature: true` download/merge tests serve `.tbz2`, so they now declare `verify_signature = false` explicitly (Portage 3.0.83 would ignore those entries from a verifying repo); the `filecache`/`drop` cases assert pool mechanics, not signature policy, so they opt out the same way. The `Packages.gz` cache test serves a `PATH`-less entry and asserts the on-disk cache only (kept unfiltered, like Portage), so it is untouched.

## fn binary_entry_needs_pretend
- The gate reads the `<pkgdir>/Packages` stanza, never the file, so a pretend-less truncated binpkg reaches the merge-time verifier instead of dying in the pass (pmtest `test_emerge_usepkgonly_fails_a_truncated_binpkg_at_merge_like_portage`).

## fn print_user_patch_table oracle (upstream `3071bc985`)
- The mismatch gate has no `--binpkg-respect-user-patches` exemption, like Portage (the oracle `16-merge-mismatch` warns under `=n`).

## tests (mixed pretend oracle)
- Oracle for the mixed pretend pins: mixed `-j` run with pretend markers on both sides (`LLM/evidence/2026-10-23-512/`; no such shape there yet — the hermetic pin is the oracle until the probe lands).

## fn download_and_verify_refuses_a_record_without_size_and_checksum_after_the_fetch
- Portage 3.0.83-r1 (`LLM/evidence/2026-10-23-500-501/`, `s2-hb-*`).

## fn run_merge_plan_refuses_a_remote_binpkg_whose_index_lacks_a_checksum
- Portage 3.0.83-r1 (`LLM/evidence/2026-10-23-500-501/`, `s2-hb-size-only`).

## fn failed_install_pkg_msg_matches_portage_failed_pkg_msg_bytes
- Backlog numbers removed from the comment (original text): The merge-phase half of `failed_pkg_msg`: `install`/`to`, never `emerge`/`for` (backlog #444: a postinst failure still merges). Ground truth: `LLM/evidence/2026-10-21-b444/portage.txt` (`>>> Failed to install ... to ..., Log file:` rows).

## fn merge_one_binary_entry_postinst_failure_matches_the_portage_endgame
- Backlog numbers removed from the comment (original text): Backlog #459 (Portage `vartree.py::dblink.merge` `_postinst_failure`, `_emerge/EbuildMerge.py::_merge_exit`, `_emerge/PackageMerge.py::_install_exit`, `Scheduler.py::_do_merge_exit`; oracle `LLM/evidence/2026-10-21-f459/`): a binary merge whose `pkg_postinst` dies still lands (files and vdb entry) but the entry reports the postinst marker, so the loop prints `>>> Completed`, skips the world record and keeps the builddir.

## fn merge_one_binary_entry_builds_under_the_entrys_own_portage_tmpdir
- Backlog numbers removed from the comment (original text): Backlog #467 (Portage `_emerge/Binpkg.py::_start` reads `settings["PORTAGE_TMPDIR"]` after `setcpv`, so `package.env` moves the binary entry's build dir; oracle `LLM/evidence/2026-10-21-r463/`). The matched directory need not exist: `Binpkg` runs no `_check_temp_dir`, the merge creates it.

## fn verified_digest_names_sort_uppercase_hashes_before_size
- Backlog numbers removed from the comment (original text): Backlog #436 (d): PORTAGE_CHECKSUM_FILTER filters hashes while preserving at least one.

## fn indexed_binpkg
- #1194: `resolve_local_binpkg` tries the single-instance file name before the numbered one, so a `$PKGDIR` holding both would hand a build the wrong file. The index `PATH` of the entry's `(BUILD_ID, BUILD_TIME)` wins.
- #1201 (2026-12-24): when that file is gone the answer is "no file", so the merge reports the stale index (as for #187) and does not take a similarly named file, which is another build. The name fallback remains for an entry the index does not name. Pin: `tests::a_build_the_index_names_is_not_replaced_by_another_file`.

## const ACCEPT_UNSIGNED_HINT (#1377, #1378)
Printed after the ignored-xpak warning of an implicit binrepo, and before the error for an unsigned gpkg at merge. Explicit sections keep Portage's warning alone: `binpkg-ignore-signature` would not list their xpak entries. Never printed under `binpkg-request-signature`, which neither setting overrides.

## backlog #1362 and #1363 (2026-12-26, B-1)
- Grounding:
  - `portage(5)` `binrepos.conf` `verify-signature`: "Controls whether PGP
    signatures should be verified for binary packages from this repository.
    Defaults to true." `make.conf(5)` `binpkg-request-signature`: "Remote
    binary packages have the equivalent of this option (`verify-signature`)
    enabled by default in `binrepos.conf`". Backlog #1377 is **WONTFIX (owner
    decision)**: `PORTAGE_BINHOST` keeps `verify-signature = true` and portuale
    keeps refusing unsigned gpkgs, printing `ACCEPT_UNSIGNED_HINT` naming
    `FEATURES=binpkg-ignore-signature` and `verify-signature = false`.
  - Portage's own pass on unsigned downloads with `location` unset/`$PKGDIR`
    (pinned 327efffc9 `Binpkg.py` `_verifier_exit` -> `bintree.inject` -> `gpkg`
    without `verify_signature`) is an accident of commingling in `$PKGDIR`
    (pops `_remotepkgs` in `_inject_file` so `get_local_repo` returns `None`
    afterwards); portuale deliberately does not copy it (#1377).
  - `portage(5)` `location`: a separate mirror cache dir (default
    `/var/cache/binhost/<name>`), "Stores downloaded binpkgs separately rather
    than commingling in PKGDIR". `get_local_repo_location` (`bintree.py:2760-2773`)
    returns `None` when `location` is unset or `location == $PKGDIR`; then
    `BinpkgFetcher` uses `getname(..., allocate_new=True)` ->
    `_allocate_filename_multi` (`bintree.py:2613-2670`, never reuses an existing
    file's path) and `inject`/`_inject_file` (`bintree.py:1913-2045`, `2214-2253`)
    writes a `Packages` stanza deduplicated by `PATH`.
- Fix shape (#1362):
  - `allocated_download_rel` (and `record_pkgdir_download` in `download_and_verify`,
    `record_index` in `fetch_remote_binpkg_for_pretend`) run **only** when the
    download directory equals `config.pkgdir` (`$PKGDIR`), so a `location` cache
    dir keeps `rel` untouched and writes no `Packages` stanza.
  - On a name clash with a different local file, `allocated_download_rel` picks
    `<cat>/<pn>/<pf>-<next_id>.<gpkg.tar|xpak>` via
    `ebuild_package::allocate_binpkg_build_id` (shared with `-B` builds). The
    multi-instance directory/filename shape matters: `portage-binpkg`'s
    `scan_binpkg_file` skips a misnamed file in `<cat>/<pn>/` or a `-<id>` file
    directly under `<cat>/` when `pkgdir-index-trusted` is off.
  - The new stanza is built by `ebuild_package::record_downloaded_binpkg_index`
    (digests of the landed file, `PATH` dedup, other stanzas preserved verbatim,
    header refreshed from `pkgindex_header(config).parent` and `Packages.gz`
    synced when `compress-index` is set).
- Fix shape (#1363):
  - `merge_one_binary_entry` calls `discard_refused_download` in `merge_binpkg`'s
    `Err(e)` arm only when the error contains `GnuPG verification failed` (both
    `Manifest GnuPG verification failed: ...` and member `.sig` failures from
    `portage-binpkg/src/gpg.rs` `run_gpg_verify` carry that substring). Non-GPG
    failures keep the downloaded file (Portage also keeps injected files on
    collision/merge errors), and `MissingDigests` still leaves `.partial` (pinned).
  - Cleanup removes the file in `$PKGDIR` and removes `Packages` stanzas with its
    `PATH` (`remove_packages_index_path`), so a later `emerge -K` finds no local
    binary to install (`emerge: there are no binary packages to satisfy ...`).
- Atlas probe (`scenarios/run.py` on `g21_binhostvar`):
  - Row 157 (#1362, run 16 `-K`): `present` before -> `gone` after (run 14 now
    saves to `a-1-2.gpkg.tar.partial` like Portage, leaves `a-1-1.gpkg.tar`
    untouched, and `Packages` has both stanzas; run 16 `-K` merges rc 0).
  - Row 158 (#1363, run 10 `-K`): `present` before -> `unclear` after **by
    `run.py`'s `needs_ok=True` rule**: its check is `has_path("/usr/share/a/f1")`
    with `needs_ok=True`, and after the fix run 10 `-K` exits 1 ("there are no
    binary packages to satisfy") with `/usr/share/a/f1` absent and nothing in
    VDB — the harm is gone; `run.py` reports `unclear` for any failed run when
    `needs_ok` is true.
  - Row 172 (#1377, WONTFIX): stays `present` (`appears unsigned` still printed).

## fn allocated_download_rel
- Pure choice of local relative destination for a download. When `config.pkgdir`
  is empty or `dest_dir != config.pkgdir` (a separate `location` cache dir or
  unit-test temp dir with `Config::default()`), returns `rel` unchanged (default
  `<cat>/<pf>.tbz2` if `rel` is empty). Otherwise returns `rel` when `dest_dir/rel`
  does not exist or already verifies against `record` (`index_has_size_and_checksum`
  + `verify_binpkg_against_index` with `PORTAGE_CHECKSUM_FILTER`), and else returns
  `<category>/<package>/<pf>-<id>.<gpkg.tar|xpak>` from `allocate_binpkg_build_id`
  (`xpak` suffix for non-gpkg, matching `_allocate_filename_multi` and portuale's
  own multi-instance naming).

## fn discard_refused_download
- Removes `binpkg_path` and its `Packages` stanza (`PATH` relative to `pkgdir`,
  header from `pkgindex_header(config).parent`) only for `entry.remote_binary`
  with `binpkg_path` under `pkgdir`. Best-effort (`let _ =`): never overwrites
  or hides the original GPG refusal error or `ACCEPT_UNSIGNED_HINT`. Even if
  `Packages` removal failed while file removal succeeded, `-K` cannot install
  it (missing file on disk fails the merge). Pins: `test_1363_refused_download_removed.py`
  (refused file absent, next `-K` rc != 0 and nothing installed; `verify-signature = false`
  control kept and reinstalls offline).

## fn merge_one_binary_entry (#1363 cleanup)
- In the `merge_binpkg` `Err(e)` arm, after `finish_install`, if `e` contains
  `GnuPG verification failed` it calls `discard_refused_download`. Only
  `!requested && emsg.contains("binpkg appears unsigned")` printing of
  `ACCEPT_UNSIGNED_HINT` and the returned error are unchanged (row 172 / #1377
  WONTFIX pin stays `present`).


## fn allocated_download_rel: one name per remote file
- 2026-12-27: `pkg_pretend`, the merge and `--fetchonly` each ask for a destination. Before a free `-<id>` name, a numbered file that already holds the remote bytes (size and digests of the record) is returned, so one remote package is saved once.
- `--fetchonly` uses the same name and always goes through `download_and_verify`; it used to accept any file at the index `PATH`, which can be a local build with other USE flags.

## refused downloads in fn merge_one_binary_entry
- 2026-12-27: whether the signature policy refused the archive is asked again with `verify_gpkg_manifest`, not read from the words of the error. A container with a signed `Manifest` but no signature on a member is refused with "signature not found", which the word test missed, so the archive stayed in `$PKGDIR` for a later `-K`.

## fn allocated_download_rel (order)
2026-12-28 (opencode review 005): a numbered file with the exact bytes answers before the free index name, or the same download was kept twice.
