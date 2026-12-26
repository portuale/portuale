# crates/portage-binpkg/src/manifest.rs
Verifying a gpkg `Manifest` at merge time and during the `$PKGDIR` scan.

## fn verify_gpkg_manifest
- Ports Portage's `portage.gpkg.gpkg._verify_binpkg` (`lib/portage/gpkg.py:1626`, `1673-1900`), checksum layer + GPG signature layer. The `DATA` lines come from Portage's `_record_checksum` / `_add_manifest` with `MANIFEST2_HASH_DEFAULTS = {BLAKE2B, SHA512}`.
- A `.gpkg.tar` is a plain (outer) tar whose members are every one exactly one level deep under a single shared prefix directory (Portage "gpkg file structure" guard).
- `#58` S5: the outer container is read in process. Portage `_verify_binpkg`'s structure rules (relative names, one level deep under one common prefix, no duplicates) and `#56`'s "a trusted name is a regular member" all come from the tar headers, before any member bytes are read.
- The regular-file discipline is the symlink-safety work: the prefix must be an actual directory and every trusted member a regular file (`symlink_metadata`, no follow), since Portage's own reader can never read through one either (see `TEST/findings/l2.md` "## #56 S0").
- A missing `Manifest` member is Portage's `MissingSignature`.
- GPG trigger (`gpkg.py:1682-1686`, `gpkg.py:1711-1712`): "if any signature exists, we assume all files have signature".
- Manifest-signature branch (`gpkg.py:1714-1731`): a failure is fatal only under Portage's own `if self.verify_signature: raise`; with `binpkg-ignore-signature` Portage falls back to the raw bytes.
- Per-file GPG branch (`gpkg.py:1764-1788`): Portage's loop verifies the `.sig` file bytes too; `f_signature` being `None` chooses plain over GPG verification, not skipping.
- Digest floor: Portage's "at least one supported checksum". Member/record set equality: Portage's `unverified_files` / `unverified_manifest` leftover checks.
- Deliberate cuts: no dropped-privilege (`nobody`/`nogroup`) `gpg` spawn when root (Portage `checksum_helper`'s `GPG_VERIFY_USER_DROP`; tests run unprivileged and production merges already run as root throughout).
- Signature verification needs the member bytes in memory (`run_gpg_verify` writes them to gpg's stdin); the digest then reuses them instead of re-reading.
- Streaming: members hash straight from the container stream (`verify_digests_reader`), so a large image member is a sequential read with no extraction to disk and no buffering.
- A truncated/corrupt member fails Portage's Manifest size+digest check on the metadata member first (`DigestException`, the skip class).

## fn verify_gpkg_manifest_metadata / fn verify_gpkg_manifest_members
- Ports Portage's `_verify_binpkg(metadata_only=True)` as used by `gpkg.get_metadata()` / `unpack_metadata()` on the local scan path (`gpkg.py:883-917`, `bintree._populate_local`). `verify_gpkg_manifest` and this scan entry share `verify_gpkg_manifest_members`; the scan passes `gpg = None`, `metadata_only = true`. Errors are `Invalid` (skip class): missing `Manifest` is Portage's `MissingSignature`, a truncated outer tar is `InvalidBinaryPackageFormat`/`DigestException`, a tampered metadata member fails its `DATA` digest. The `image*` members are not hashed (Portage's `if os.path.basename(f).startswith("image") and metadata_only: continue`) but their Manifest record and header size are checked; the merge-time full call verifies their digests. With `gpg = None` no `.sig`/GPG subprocess runs: the `DATA` records are parsed from the raw clear-signed Manifest (armor lines skipped) per the deliberate scan-side cut in `metadata.md`.
- `verify_gpkg_manifest_metadata` and `verify_gpkg_manifest` both call `verify_gpkg_manifest_members(VerifyGpkgManifestMembersArgs { gpkg_path, members, gpg, metadata_only })`. `verify_gpkg_manifest` keeps the public `Result<(), String>` signature, mapping the shared helper's `BinpkgError` message; `parse_gpkg_manifest_records` holds the `DATA`-line parser shared by both modes.
