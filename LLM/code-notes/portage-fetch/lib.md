# crates/portage-fetch/src/lib.rs
Portage SRC_URI flattening, Manifest digest parsing, and content-digest verification.

## module
- Ported from `lib/portage/manifest.py` (`Manifest.parseManifest2`, narrowed to `DIST` lines), `lib/portage/util/__init__.py` (`grabdict`, narrowed to `profiles/thirdpartymirrors`), and `lib/portage/package/ebuild/fetch.py` (SRC_URI handling, `mirror://` resolution, `FETCHCOMMAND`/`RESUMECOMMAND` selection, `varexpand`+`shlex.split`, digest checks).
- The network half (the `wget` subprocess invocation) lives in `portuale/src/fetch.rs`; kept out of this crate so its logic stays 100% testable offline.
- SRC_URI grammar: PMS 3.1.6 plus Portage extensions (`mirror://` resolution, `mirror+`/`fetch+` prefixes from `fetch.py:1103-1106`, a Portage extension, not PMS). PMS's own local-filename override is the "arrow" rename. No `||` groups: PMS 8.2.6.5 ("any-of dependencies (`||`) are not allowed" in SRC_URI), a grammar restriction, not a simplification. Portage's own `use_reduce(is_src_uri=True)` likewise leaves a bare `||` token alone rather than parsing it as a group opener the way DEPEND strings do.
- Manifest2 format (`_manifest_re`, confirmed by reading `lib/portage/manifest.py`): `DIST <filename> <size> <HASH1> <hex1> [<HASH2> <hex2> ...]`, one unmodified `blake2b`-hashers hex digest plus a `sha512` one; `MANIFEST2_HASH_DEFAULTS = frozenset(("BLAKE2B", "SHA512"))` (`lib/portage/const.py`). Verified via the standard BLAKE2b-512 and SHA-512 algorithms (`blake2`/`sha2` crates), not reimplemented from scratch.
- Portage Manifest2 format (`lib/portage/manifest.py`'s own `_manifest_re`, confirmed by reading it): `DIST <filename> <size> <HASH1> <hex1> [<HASH2> <hex2> ...]`, one Portage, unmodified `blake2b`-hashers hex digest, plus a `sha512` one -- verified here via the Portage, standard BLAKE2b-512 and SHA-512 algorithms (`blake2`/`sha2` crates), not reimplemented from scratch.
- KNOWN, DOCUMENTED GAPS (v1 scope, matching portuale's own "narrow v1, document the cut" pattern): `mirror://` resolution and the fetch-command family below are ported narrowed, with each cut documented at its item.
- Portage's `grabdict(..., recursive=1)`'s own directory-form (`/etc/portage/mirrors/` as a directory of drop-in files) isn't reproduced, only the plain-file form, the same narrowing `profiles/thirdpartymirrors` itself already has.
- `mirror://` scope cuts: resolution consults the ebuild's own repo's `profiles/thirdpartymirrors` (via `ebuild_phases::repo_root_for` at the call site in `portuale/src/fetch.rs`) and admin-configured `custommirrors` (`${PORTAGE_CONFIGROOT}/etc/portage/mirrors`, plain-file form only; Portage's `grabdict(..., recursive=1)` directory form `/etc/portage/mirrors/` as drop-in files isn't reproduced, the same narrowing `profiles/thirdpartymirrors` itself already has). Portage's `custommirrors["local"]` filesystem-path/local-network fast-path lookup (`fetch.py:1017-1029`, the `fsmirrors`/`local_mirrors` split) isn't reproduced either; a `mirror://local/...` token still resolves normally through `resolve_mirror_candidates` (Portage's own `if mirrorname in custommirrors:` check doesn't treat `"local"` specially), and the fetch loop (`portuale/src/fetch.rs`) handles the local meaning. Portage `random.shuffle`s the `thirdpartymirrors` half of the candidate list (load-balancing); not replicated: portuale's "pinned, reproducible" test philosophy rules out non-determinism, and shuffling only affects which mirror is tried first, not correctness (every candidate is digest-verified after fetching regardless).
- Mirror roots become file URLs through the mirror's own `layout.conf` (Portage's `async_mirror_url`): `layout` (the `flat`/`filename-hash`/`content-hash` path math) and `mirror_cache` (`.mirror-cache.json`, URL quoting) here, the download and caching in `portuale/src/fetch.rs::mirror_url`. Flat is NOT a safe default: `distfiles.gentoo.org` publishes only `0=filename-hash BLAKE2B 8` and 404s the flat path (checked 2026-09-14).
- Fetch ordering is `assemble_candidates`' shape (`portuale/src/fetch.rs`, Portage `fetch.py:1099-1192`): one list per distfile however many SRC_URI entries name it -- local mirrors, public `GENTOO_MIRRORS`, inline `mirror://` expansions, then the literals last-listed first plus the third-party expansions (appended, or prepended under `RESTRICT=primaryuri`), each location attempted once (Portage's `tried_locations`); pinned against Portage's `fetch(..., listonly=1)` output. Still cut: Portage shuffles the `thirdpartymirrors` half (load-balancing; portuale stays deterministic).
- All ten [`MANIFEST_HASH_NAMES`](#const-manifest_hash_names) hashes
  verify; any other hash name in a Manifest entry is silently ignored.
  Same "standard hash, not reimplemented from scratch" reasoning
  `ebuild_merge.rs`'s MD5 CONTENTS digest established for `obj` entries.
- No AUX/MISC/EBUILD Manifest line support: portuale never needs to verify anything else a Manifest records.
- A missing `Manifest` (or missing `thirdpartymirrors`) file is an empty map, not an error: the same "nothing recorded yet" tolerance `portage_repo::list_candidates` gives a missing repo directory.

## struct SrcUriEntry
- `override_mirror` (Portage `fetch.py:1103`): this URI token had a `mirror+` prefix. Portage `file_restrict_mirror = (restrict_fetch or restrict_mirror) and not override_mirror` -- so a `mirror+` URI re-permits the public mirror list for its file even under `RESTRICT=mirror`. Implies `override_fetch` too.
- `override_fetch` (Portage `fetch.py:1104`): `mirror+` or `fetch+` prefix, exempting this one URI under `RESTRICT=fetch`.
- `override_mirror`: Portage `file_restrict_mirror = (restrict_fetch or restrict_mirror) and not override_mirror`.
- `override_fetch`: Portage `if (restrict_fetch and not override_fetch)` skips a normal URI entirely under `RESTRICT=fetch`; `fetch+` exempts this one URI. Portuale's fetch path doesn't model `RESTRICT=fetch` yet, so today this only guarantees the `fetch+` prefix is stripped so the URL is valid (see `portuale/src/fetch.rs`); what each override relaxes is decided there.

## fn parse_list
- Callers pass a USE membership check for SRC_URI itself (portuale's always-empty USE set, the same v1 cut every other execution slice already has), or an always-true closure to compute the `AA` variable (every file SRC_URI could ever reference, regardless of USE -- PMS's own definition of `AA`).
- A `mirror+`/`fetch+` prefix is stripped off the URI token and records which restriction(s) it overrides (Portage `fetch.py:1103-1106`). `mirror+` implies `fetch+` (Portage `override_fetch = override_mirror or ...`).

## fn parse_thirdpartymirrors
- Comment rule is Portage's `grabdict` per-token truncation (not just whole-line): any token from the first `#`-prefixed one onward is dropped. Bare names with zero URLs (and blank lines) are skipped: Portage's `empty=0` default.
- A whole line starting with `#`, or any token from the first `#`-prefixed one onward, is a comment (Portage `grabdict`'s own per-token truncation, not just whole-line).

## fn resolve_mirror_candidates
- Portage `fetch.py:1136-1160`: `<name>` is looked up in `custommirrors` first, then `thirdpartymirrors`, expanding to `<mirror_root>/<path>` per root (Portage's comment: "Try user-defined mirrors first", `fetch.py:1143`).
- A `mirror://` token whose name isn't known to either map, or that's malformed (`mirror://` with no further `/` at all), yields no candidates -- Portage's own `writemsg` warning, not a hard error; the caller still fails loudly if this leaves a file with no working candidate at all, the same Portage end result. The unknown-name warning is emitted by `unknown_mirror_name`'s caller (`portuale::fetch::expand_mirror_entries`).
- Order is Portage's exact order (its comment: "Try user-defined mirrors first"): `custommirrors` roots for the name, then `thirdpartymirrors` roots; each side string-built identically (`cmirr.rstrip("/") + "/" + path` / `locmirr.rstrip("/") + "/" + path`). Portage `random.shuffle`s the `thirdpartymirrors` half only (deliberately not replicated; see module notes).
- Usable uniformly for every `SrcUriEntry.uri`: a non-`mirror://` URI returns unchanged as its own single candidate.

## fn unknown_mirror_name
- Ports the condition behind Portage `fetch.py:1159-1162` (`!!! No known mirror by the name: <name>`): for a `mirror://<name>/<path>` URI, returns `<name>` when it is in neither `custommirrors` nor `thirdpartymirrors`. `None` for a non-`mirror://` URI, a malformed token with no slash (Portage's separate `Invalid mirror definition` warning is not modelled), or a known name. Added for #1392; pinned by `unknown_mirror_name_reports_only_an_unknown_named_mirror` and the pmtest `test_1392_unknown_mirror_warns.py`.

## fn digests_variable
- Portage `fetch.py:1797-1803`: `" ".join(f"{k.lower()}:{v}")` over every hash (the `size` entry excluded), e.g. `blake2b:<hex> sha512:<hex>`.
- Portage preserves the `Manifest` line's hash order (`portage.manifest`'s parser builds an insertion-ordered dict); portuale's `DistfileDigests` carries a `HashMap`, so the names are sorted instead. The shipped tree's `BLAKE2B`-then-`SHA512` order matches the sort (200/200 sampled `DIST` lines, 2026-09-16); a hand-written reverse-order Manifest would differ. Recorded in `docs/history/02.68-74.md` §6.

## struct FetchCommands
- Portage `fetch.py:1652-1700`'s fetch-command family, resolved from the config (`FETCHCOMMAND`, `RESUMECOMMAND`, and the per-protocol `FETCHCOMMAND_<PROTO>` / `RESUMECOMMAND_<PROTO>` variants). `None` (and an absent protocol key) means the `make.globals` default.
- The `select` method mirrors Portage's selection (`fetch.py:1652-1662` for fetch, `:1680-1690` for resume): the protocol variant first, then the plain name.

## struct FetchCommandVars
- Portage `fetch.py:1795-1811`'s non-path substitution inputs: the distfile's `DIGESTS` string and the `PORTAGE_SSH_OPTS` setting.

## fn expand_and_split
- Portage `varexpand` + `shlex.split` over the selected command (`fetch.py:1813-1820`): variables are substituted, then the string is split into argv with POSIX quoting rules -- never run through a shell.

## struct PlannedFetch
- Portage `fetch.py:1652-1716` through `:1830`: select `FETCHCOMMAND` (or its protocol variant) and `RESUMECOMMAND` (both are selected and checked, regardless of which one this attempt runs), warn about a command without `${FILE}`, substitute `${URI}`/`${FILE}`/`${DIGESTS}`/`${DISTDIR}`/`${PORTAGE_SSH_OPTS}`, and spawn the subprocess (never an in-process HTTP client).
- A failed fetch (fresh or resumed) keeps a non-empty partial for the next candidate or run; an empty file is removed -- Portage `fetch.py` leaves a short partial so the retry and next run resume it.

## const MANIFEST_HASH_NAMES
- The exact 10-name table S0 recorded for Portage 3.0.83
  (`LLM/evidence/02.941`, #941 S1): `hashfunc_map`/`get_valid_checksum_keys`
  (`checksum.py:158-181`) -- MD5 SHA1 SHA256 SHA512 always, plus RMD160
  WHIRLPOOL BLAKE2B BLAKE2S SHA3_256 SHA3_512 when hashlib provides them.
  One table shared by hash (`manifest_write::hash_file`), verify
  (`verify_digests`) and the streaming reader (`verify_digests_reader`).
- `canonical_manifest_hash` uppercases first, so lowercase input matches
  and output keys stay uppercase-canonical; `ManifestHasher` holds one
  streaming hasher per name so a single pass feeds every requested hash.

## fn digests_usable (#1013)
- A Manifest line whose hashes are all unknown (or not computable here) is refused with `IncompleteDigests`, Portage 3.0.83's wording `incomplete digests: <NAMES>` (capture `LLM/evidence/09.968/t3-strict.txt`, Case 1); before, a size-only pass verified a file whose only digest was `NOSUCHHASH`. A line mixing a known and an unknown name still verifies through the known one; a line with no hashes at all is left to the caller. Both verifiers run it after the size check, so a size mismatch is still reported first.
- `portuale/src/fetch.rs` also calls it once per file before the lock and every download, so the refusal is one error naming the algorithms, not a loop over mirrors that renames a good file to `._checksum_failure_N`. The gpkg Manifest parser already refuses a record without a supported checksum earlier (`carries no supported checksum`), pinned by a test beside it.

## fn verify_digests_reader
- The bytes come from a reader -- the gpkg outer-container member stream (`#58` S5), so a large member is neither buffered in memory nor copied to a scratch file. `name` labels the member in the error messages (the `path` field the file variant fills with the on-disk path).

## fn apply_checksum_filter
- Ports `portage.checksum._hash_filter` + `_apply_hash_filter`: whitespace tokens uppercased, a leading `-` negates, `*` matches every hash, the last matching token wins; an empty filter or one whose last token is `*` is transparent; at least one hash always survives. Moved here from `portage-binpkg` so distfile (`filter_distfile_digests`) and binpkg (`selected_digest_names`) verification share it. Hash names are compared case-insensitively so a lowercase Manifest key is filtered too.

## fn filter_distfile_digests
- Applies `apply_checksum_filter` to a Manifest entry's known hash names (`canonical_manifest_hash`), preserving `size` and keeping the original entry when the filter is transparent, removes nothing, or there is at most one known hash -- the unknown names therefore stay for `digests_usable`, and only a real narrowing drops them, mirroring Portage's `_apply_hash_filter` (which counts only `hashfunc_keys` and rebuilds a narrowed dict without the unknown keys).

## fn plan_fetch_command
- Both `FETCHCOMMAND` and `RESUMECOMMAND` are selected and `${FILE}`-checked regardless of which one this attempt runs (`fetch.py:1667-1716`).
- The `${FILE}` refusal, verbatim: each command missing the parameter prints its own `!!! <VAR> does not contain the required ${FILE} parameter.` line, then the shared make.conf(5) hint, and the fetch aborts only when the distfile name differs from the URL basename (`fetch.py:1713-1715`: `if myfile != os.path.basename(loc): return 0`). When the names match, Portage falls through and runs the command anyway (`wget -P "${DISTDIR}" "${URI}"` still lands the right file).
- `FILE` divergence: Portage downloads to `<myfile>.__download__` (`_download_suffix`, `fetch.py:63`) and renames after verification. The transport still writes to the `dest` its caller passes; `portuale/src/fetch.rs`'s verified source fetch now passes `<myfile>.__download__` so the final name only appears after verification, while `fetch_unverified` still writes `dest` directly. The original cut is recorded in `docs/history/02.68-74.md` §6.

## struct QuietFetchError
- Carries the transcript as data so the caller can shape a Portage-style message from it instead of leaking it onto the terminal.

## fn download_with_commands_quiet
- The capturing sibling of `download_with_commands`: same command selection, `${FILE}` check, substitution and spawn, but the child's stdout is dropped and stderr captured. On success it now returns the captured stderr (`String`) so the binhost index refresh can read `--server-response` headers (`Last-Modified`); on failure the same transcript travels in [`QuietFetchError::stderr`] (#1383). `download_via_wget_quiet`, `download_via_wget_quiet_with` and `download_via_wget_quiet_with_progress` return the transcript too. The captured stream also shapes Portage's `!!! [repo] Error fetching ...` pair for the binhost refresh.

## mod tests
- `SPAWN_SERIAL` (#128): `ETXTBSY` here is a cross-thread fd race, not a name collision, and `fs::write`'s own handle is not the one that matters: it closes before the spawn. All threads of one test process share a single fd table, so a `Command` fork that happens while any thread still has a script open `O_WRONLY` copies that fd into the child. `fork` shares the file description, so the writer's own close does not drop the inode's write count -- the child's copy still pins it until that child itself execs (dropping the `O_CLOEXEC` fd). Captured with `strace -f -tt` (2026-09-21): thread A opens `wget-p.sh` for write at t0 and closes at t2; thread B's `clone3(CLONE_VM|CLONE_VFORK)` for another test's child lands at t1, between them; A's own child then `execve`s `wget-p.sh` before B's child has exec'd, and the kernel answers `Text file busy` even though A's write handle is long closed. Holding the lock across each script write (`stub_fetch_script`) and each spawn (`download_serialized`, which returns only after the child has exited) makes fork-during-write impossible. Data-file writes (`source.tar.gz`, manifests, ...) stay outside the lock: pinning those is harmless, since `execve` only checks the exec'd file.
- `tempdir`: the clock alone cannot discriminate two tests (parallel threads share the pid and can start within the same tick), so a process-wide counter makes the name unique by construction whatever the clock resolution is. Uniqueness alone does not fix #128's `ETXTBSY` (see `SPAWN_SERIAL`); a shared dir would still break the tests' file assertions.
- `fetch_commands_select_the_protocol_variant_then_the_plain_name`: a default-constructed family selects the shipped make.globals templates (an absent config key means "default", never "unset", #70 R2 / T2). The R4 oracle below is `FETCHCOMMAND_SSH` (`make.globals:70`, resolved by R1).
- `expand_and_split_matches_portage_varexpand_on_fetchcommand_ssh` (#70 R4 oracle): captured 2026-09-16 (portage 3.0.82.2) with `python3 -c "from portage.util import varexpand; import shlex; print(shlex.split(varexpand(CMD, mydict=VARS)))"`. Unset `PORTAGE_SSH_OPTS`: `['bash', '-c', 'x=${2#ssh://} ; host=${x%%/*} ; port=${host##*:} ; host=${host%:*} ; [[ ${host} = ${port} ]] && port= ; exec rsync --rsh="ssh ${port:+-p${port}} ${3}" -avP "${host}:/${x#*/}" "$1"', 'rsync', '/var/cache/distfiles/foo-1.0.tar.gz', 'https://example.org/distfiles/foo-1.0.tar.gz', '']`. Set to `-o ServerAliveInterval=5 -o User=portage`: same argv with that string as the last element.
- `expand_and_split_varexpand_unknown_vars_and_escapes_match_portage`: captured with the same python command; `['cp', 'x']` for the unknown-vars line.
- `download_with_commands_warns_for_both_commands_and_aborts_only_when_renamed` (#70 R3): the abort's messages travel in the `Err` (where this crate's callers surface command diagnostics).
- `flatten_src_uri_negated_conditional_is_active_when_the_flag_is_unset`: `is_set` here stands in for the always-empty USE set (every flag unset).
- `verify_digests_accepts_a_real_matching_file` / `verify_digests_reader_matches_verify_digests_on_the_same_bytes`: the digests are the standard test-vector values for the literal bytes "hello world", not invented. The gpkg outer-container path (`#58` S5) streams a member through the reader variant; the bytes and the two digests are the same "hello world" vectors as the file tests.
- `apply_checksum_filter_matches_portage` / `filter_distfile_digests_keeps_the_size_and_the_surviving_hash`: the `PORTAGE_CHECKSUM_FILTER` token grammar (`-* SHA512`, `* -SHA512`, `sha512`, lone-hash survival, transparent `*`/empty/absent) and the entry-level narrowing (size kept, filtered hash dropped).
- `parse_thirdpartymirrors_reads_a_real_grabdict_style_file`: `bare-name-no-urls` pins the `empty=0` skip.
- `resolve_mirror_candidates_tries_custommirrors_before_thirdpartymirrors`: Portage's "Try user-defined mirrors first".
- `unknown_mirror_name_reports_only_an_unknown_named_mirror`: #1392, the unknown-name predicate for Portage's `No known mirror by the name` warning (known names, malformed and non-mirror URIs return `None`).
- `shell_split`: inside double quotes only `\"`/`\\` lose the backslash; `\$`, `` \` ``, `\ ` keep it (fetch commands run through `shlex.split`, not a shell).

## type FetchProgress
- The progress callback is `&(dyn Fn(u64) + Sync)`: the size of the destination file as the child writes it. It is `Sync` because it crosses into the poll loop; it is not `Send` because that loop runs on the waiting thread.
- The size comes from the file, never from the child's output. `FETCHCOMMAND` is a user setting, so the child may be any program, and wget's own progress bar depends on its version, locale and flags (`--quiet`, `-nv`, `-q`); parsing it would tie the events to one transport. A file that the command writes is the one observable every transport shares.

## fn wait_reporting
- Portage waits for the fetch child and shows no structured progress; the size of `dest` every `PROGRESS_INTERVAL` (250 ms) is portuale's own observation, selected by the owner on 2026-12-04 (review B2). One call also happens after the child exits, so the last report is the finished file.
- The reported size is clamped to the largest seen: a fresh command truncates the destination and a failed fresh fetch removes it, and a progress line must not step backwards. A destination removed before the last poll therefore reports the largest size observed, not 0.
- The callback runs on the waiting thread, never a timer thread, so it cannot outlive the download or race a later file.
- `download_with_commands` and `download_with_commands_stdout` inherit or redirect the child's stderr, so polling their `try_wait` cannot deadlock on a full pipe. `download_with_commands_quiet` captures stderr with `Command::output`, which consumes the child and drains the pipe itself; polling there would need a reader thread, so that variant reports the final size once after the wait (its callers are index/`layout.conf` refreshes, not package fetches).

## mod tests (progress)
- `progress_follows_the_file_while_the_command_runs`: the stub appends to `${DISTDIR}/${FILE}` in three steps 0.3 s apart, so a 250 ms poll necessarily observes growth; the assertions are the contract (non-decreasing, at least two calls, final call equals the file size) rather than a fixed call count, which the scheduler controls.
- `no_progress_keeps_the_plain_wait`: `progress: None` takes `Child::wait` directly -- same result, same exit status, same partial removal as before the callback existed.
