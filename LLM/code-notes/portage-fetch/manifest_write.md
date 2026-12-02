# crates/portage-fetch/src/manifest_write.rs
Shared Manifest writer (#863 S5): hashing, line format, sorted render, atomic write.

## module
- Byte format is Portage's (`manifest.py:91-95` `Manifest2Entry.__str__`, `:258-260` sort, `:300-346` write): hash names sorted after `size`, entries sorted `AUX < DIST < EBUILD < MISC`, one `\n` per line, no write when the bytes are unchanged.
- sestante's `gemato/create.rs` now calls this module for its line render, atomic write and hash-list read (S1 of the shared-writer slice); its private copies are deleted.

## fn entry_line
- Generalized to `(tag, path, size, pairs)`: renders one `TAG path size HASH hex ...` line, pairs in the order given. `ManifestEntries::render` sorts the pairs and passes the `EntryType` tag; gemato passes `MANIFEST`/`DATA`/`DIST`/legacy tags with its own escaped path. One line-renderer for both callers; `render` output is unchanged (its sort test still pins it).

## fn layout_hashes
- Moved here from `gemato/create.rs` (S1 of the shared-writer slice); `create.rs` keeps only a `pub use` so `qmanifest -g` is untouched. The computability filter is this crate's `canonical_manifest_hash`, which names exactly the ten hashes `portage-binpkg::bytes_hex_digest` computed, so accepted `manifest-hashes` are unchanged; the `BLAKE2B SHA512` fallback moved with it.

## fn write_atomic
- Moved here from `gemato/create.rs` (same dot-tmp plus pid, mode 0644, same error text). `write_if_changed` is now compare-then-delegate, same signature and skip semantics; its temp name changed scheme, which is unobservable (renamed on success, removed on error).

## fn hash_file
- #941 S1: hashes any of the 10 S0 names in one streaming pass
  (`ManifestHasher`); an unknown name warns on stderr and is dropped,
  never refused (Portage `manifest.py:147-170` intersects the request
  with its valid keys; `repository/config.py:1631-1650` warns).
- Test literals are the `printf 'hello'` outputs of
  `md5sum`/`sha1sum`/`sha256sum`/`sha512sum`/`b2sum`, `python3 -c hashlib`
  (BLAKE2S, RMD160, SHA3_256, SHA3_512), and Portage's own
  `perform_checksum` (WHIRLPOOL, absent from host `hashlib`).
