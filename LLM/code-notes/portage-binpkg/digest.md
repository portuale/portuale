# crates/portage-binpkg/src/digest.rs
Digest checks of a `$PKGDIR` binpkg against the index, and checksum-failure renames.

## fn file_mtime
- Portage `os.lstat(...)[stat.ST_MTIME]` -- whole seconds, the same integer Portage's own `_mtime_` index field records (`bintree.py:2306`'s `d["_mtime_"] = str(st[stat.ST_MTIME])`).

## struct BinpkgDigestMismatch
- A merge-time binpkg size/digest mismatch: Portage `_emerge/BinpkgVerifier._digest_exception`'s own `(name, value, expected)` triple (`BinpkgVerifier.py`), where `name` is `"size"` or a hash name (`"MD5"`, `"SHA1"`, ...), `got` the live file's value and `expected` the `<pkgdir>/Packages` index's claim.
- `name`: `"size"` or the hash name, exactly as Portage reports it.

## fn verify_binpkg_against_index
- Portage `_emerge/BinpkgVerifier` + `bintree._get_digests` (backlog #174, #578): verify a binpkg at merge time against the index record that vouches for it -- shared by the local `$PKGDIR` merge path and the remote download path (`download_and_verify`, which used to check MD5/SHA1 only). The size (`SIZE`, via the shared `parse_index_size`) is checked first via `stat(2)`; then every digest the record carries that survives `PORTAGE_CHECKSUM_FILTER` (`None` disables the filter) is hashed over the file and compared, in ASCII-sorted order (`VERIFIED_DIGESTS`, matching `checksum.verify_all`'s `sorted()`; Portage's own remote path walks frozenset order, so no order is canonical there). A record with no parseable `SIZE` verifies nothing (Portage's own `if "size" not in digests: return OK` in `BinpkgVerifier._start`). Ports Portage's `_emerge/BinpkgVerifier` + `bintree._get_digests`.
- Portage 3.0.84 (`BinpkgVerifier._start`/`_digester_exit`) caches successful verifications on `bintree._verified_pkgs`, keyed by `(st_dev, st_ino)` with `(st_size, st_mtime_ns, sorted(digests.items()))`. Portuale keeps the equivalent process-global map in `verified_pkgs()`; a rename keeps the identity, so a fetched `.partial` renamed into place is not rehashed at merge, while changed content/expectations or a failed hash rehash. The cache lives for the process lifetime (portuale has no long-lived bintree object).
- The local merge path passes the configured `PORTAGE_CHECKSUM_FILTER` (previously unfiltered); Portage applies the filter to local packages too (`BinpkgVerifier._start:41-44` has no remote gate).
- Mismatch order note: `size` first, then the surviving hashes in `VERIFIED_DIGESTS` order; only the first mismatch is returned.
- The name list comes from the shared `selected_digest_names`, so the verifier and the digest-names success line (`verified_digest_names_filtered`) always see the same set -- the way Portage verifies and prints the same filtered digests (`BinpkgVerifier.py:41-46`, `:122-127`).

## const PKGINDEX_HASHES / fn pkgindex_digests
- Portage 3.0.84's `_pkgindex_hashes` is `["MD5", "SHA1", "BLAKE2B", "SHA512"]` (order kept; `BLAKE2B` and `SHA512` added). `pkgindex_digests(bytes)` returns each `(name, hex)` pair in that order for the `Packages` index writers (`ebuild_package`, `quickpkg`, `global_updates`, `emaint binhost`). `MD5` and `SHA1` remain for transition.

## fn parse_index_size (#578)
- The one `SIZE` parse used by both verifiers and the remote guard: `str.trim()` (Unicode whitespace, like Python `int()`), one optional `+`/`-` sign, then ASCII digits. A negative (or out-of-`u64`-range) value parses in Portage too (`int("-1") == -1`) but matches no file, so it maps to `Some(u64::MAX)` and both paths fail the size check exactly as Portage's `st_size != -1` does. Garbage (`"x"`, `""`, `"++1"`) is `None`: Portage drops `size` from its digests then (local: verify nothing; remote: missing-digests refusal). The underscore quirk (`int("46_18") == 4618`) is observed in S0 and recorded in `LLM/portage-quirks.md`, not copied.

## fn index_size_expected (#578)
- The `Expected:` value for a size mismatch: the parsed number, except a sentinel parse (negative/out-of-range `SIZE`) prints the index's own trimmed text (leading `+` stripped) the way Portage prints its parsed `int` (`-1`, not the sentinel).

## fn apply_checksum_filter
- Moved to `portage_fetch::apply_checksum_filter` so distfile fetch and the binpkg verifier share one implementation; `selected_digest_names` calls it. Ports `portage.checksum._hash_filter` + `_apply_hash_filter`: filters hash names against `PORTAGE_CHECKSUM_FILTER`, always preserving at least one hash (backlog #436d).

## const VERIFIED_DIGESTS (#578, #582)
- Every digest the verifier hashes: `BLAKE2B BLAKE2S MD5 RMD160 SHA1 SHA256 SHA3_256 SHA3_512 SHA512 WHIRLPOOL`, ASCII-sorted like `verify_all`'s `sorted(verifiable_hash_types)`; `size` is handled separately, never filtered. This is also the full `get_valid_checksum_keys()` set, so the remote guard (`index_has_size_and_checksum`) reads it instead of keeping a second list.
- No WHIRLPOOL drop is ported. Portage's `_filter_unaccelarated_hashes` (`checksum.py:294-310`) drops `WHIRLPOOL` only when `_whirlpool_unaccelerated` is true, which happens only when the bundled C module is missing (`checksum.py:159-168`). The S0 probe on the reference host shows `False` / `bundled-c` (`LLM/evidence/2026-10-26-575-residues/t4/s0-checksum-origins.txt`), so Portage never drops it there; portuale's `whirlpool` crate is native code, the same situation as `bundled-c`.

## fn file_hex_digest
- The same whole-file readers Portage's `perform_multiple_checksums` runs for a `Packages` entry: `MD5`/`SHA1`/`SHA256`/`SHA512`, plus `RMD160` (`ripemd` crate), `BLAKE2B`/`BLAKE2S` (`blake2` crate), `SHA3_256`/`SHA3_512` (`sha3` crate, #578 -- S0 shows Portage verifies them via hashlib on the reference host) and `WHIRLPOOL` (`whirlpool` crate, #582).

## fn bytes_hex_digest
- The in-memory half of `file_hex_digest` (same match, over `&[u8]`; `file_hex_digest` reads the file then calls it): the index writers hash their already-read file bytes through it (all four `_pkgindex_hashes` fields via `pkgindex_digests`) instead of keeping their own hasher pair.

## fn checksum_failure_rename
- Ports `portage.package.ebuild.fetch._checksum_failure_temp_file` (`fetch.py:293`); a same-size same-md5 duplicate is reused instead (the corrupt file is unlinked, Portage's own `os.unlink(filename)`).
- Match the `mkstemp` name shape exactly (`<rand>` is `[a-z0-9_]{8}`); the loop retries on the (absurd) collision instead of clobbering.

## fn checksum_failure_rand
- Ports Portage's `tempfile.mkstemp("", <basename> + "._checksum_failure_.", dir)` (`fetch.py:692-696`): the trailing random part is 8 characters from `tempfile._RandomNameSequence.characters` (`"abcdefghijklmnopqrstuvwxyz0123456789_"`), `os.urandom`-seeded.
- Portage `tempfile._RandomNameSequence`'s own 8-character name (`tempfile.py`: 8 `choices` over `"abcdefghijklmnopqrstuvwxyz0123456789_"`): 8 bytes from the OS mixed onto the same 37-character alphabet. The `attempt` salts the deterministic fallback (no OS entropy available) so retries still vary; the caller re-checks `exists()` either way.

## fn digest_failure_block
- Portage `_emerge/BinpkgVerifier._digest_exception`'s own failure block (`BinpkgVerifier.py`), byte-shaped: a leading blank line, three `!!!` lines (the path, the `Failed on <name> verification` reason, `Got`/`Expected`), then the bare `File renamed to '<path>'` line (no `!!!` prefix, Portage's own `f"File renamed to ..."`).
- Portage emits it through the scheduler (stdout + package log); portuale prints it to stdout.
- `renamed` is the `checksum_failure_rename` result -- when the rename itself failed the caller passes the original path (the file is still there), so the line always names a real location.

## fn index_has_size_and_checksum
- Ports the guard at the top of `BinpkgVerifier._start`: `self.pkg.remote and not ("size" in digests and digests.keys() - {"size"})`. `digests` is `bintree._get_digests`: every `get_valid_checksum_keys()` key with a non-empty value, plus `size` only when `int(SIZE)` parses. So SIZE alone, a checksum alone and neither all fail with the same text (verified on 3.0.83-r1, `LLM/evidence/2026-10-23-500-501/txt/s2-hb-*`); the guard runs before `PORTAGE_CHECKSUM_FILTER` is applied. Only remote records go through it: a local `$PKGDIR` record without `SIZE` still "verifies nothing" (`verify_binpkg_against_index`), as in Portage. Backlog #501.
- Reads `VERIFIED_DIGESTS`, which is exactly the `get_valid_checksum_keys()` set, so there is one digest-name list in the crate (`selected_digest_names` and the display path share it too).

## fn missing_digests_block
- `BinpkgVerifier._missing_digests_exception` text, byte for byte; unlike `_digest_exception` it renames nothing and has no `Got`/`Expected`/`File renamed` lines.

## fn parse_index_size
2026-12-28: reads a plain file size only. A `SIZE` that is no number (`x`, `-1`) fails `verify_binpkg_against_index` with the text of the record as the expected value; before, it switched off every check, digests included. No `SIZE` at all still checks the digests.
