# crates/portage-fetch/src/manifest_write.rs
Shared Manifest writer (#863 S5): hashing, line format, sorted render, atomic write.

## module
- Byte format is Portage's (`manifest.py:91-95` `Manifest2Entry.__str__`, `:258-260` sort, `:300-346` write): hash names sorted after `size`, entries sorted `AUX < DIST < EBUILD < MISC`, one `\n` per line, no write when the bytes are unchanged.
- sestante's `gemato/create.rs` has a private copy of the same pieces; switching it over is a filed residue.

## fn hash_file
- #941 S1: hashes any of the 10 S0 names in one streaming pass
  (`ManifestHasher`); an unknown name warns on stderr and is dropped,
  never refused (Portage `manifest.py:147-170` intersects the request
  with its valid keys; `repository/config.py:1631-1650` warns).
- Test literals are the `printf 'hello'` outputs of
  `md5sum`/`sha1sum`/`sha256sum`/`sha512sum`/`b2sum`, `python3 -c hashlib`
  (BLAKE2S, RMD160, SHA3_256, SHA3_512), and Portage's own
  `perform_checksum` (WHIRLPOOL, absent from host `hashlib`).
