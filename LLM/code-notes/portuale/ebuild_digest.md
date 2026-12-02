# crates/portuale/src/ebuild_digest.rs
`ebuild digest` / `manifest` (#863 S5-S6).

## module
- Port of `digestgen.py:44-232`, split by step: read versions, decide what to fetch, fetch, build entries, write.
- Existing complete `DIST` entries are kept (Portage's `assume-digests`, a default FEATURE, `make.globals:77`; `digestgen.py:187-190`, `manifest.py:536-556`), so a same-size file that differs from its entry is kept and `ebuild fetch` reports the mismatch. `--force` drops only the entries of the ebuild named on the command line (`bin/ebuild:221-247`).
- A file with no entry is downloaded without any digest check and gets one (Devmanual `general-concepts/manifest`: `ebuild foo.ebuild manifest`).
- Thin repo (`thin-manifests = true`): DIST lines only; any other repo also EBUILD, MISC, AUX (`manifest.py:603-647`). A foreign tag in an existing Manifest is refused naming the line; Portage drops it silently.
- Opt-in GPG signing (S1): `sign-manifests = true` clear-signs the package Manifest with the `PORTAGE_GPG_KEY` key (see `## fn write_manifest_signed`); anything else stays byte-identical. Hashes are Portage's 10-name table (`manifest-hashes`, widened in `portage-fetch`).
- Round-trip pin for the widened table: a Manifest written by `digest` under `manifest-hashes = SHA256 WHIRLPOOL BLAKE2B SHA512` is accepted by `fetch`'s `verify_digests`, not just the old BLAKE2B/SHA512 pair (`manifest_written_with_new_hash_names_is_accepted_by_fetch`, grounded in `LLM/evidence/02.941/host-digest-4hashes.Manifest.txt`).

## fn files_to_fetch
- `digestgen.py:99-127`: no entry and no file; entry and a file of another size; incomplete entry and no file.

## struct ManifestSettings.sign_manifests
- `metadata/layout.conf`'s `sign-manifests` (`portage-repo/src/manifest_settings.rs`), read from the package's own repo root, never cwd-dependent. Opt-in (default false): Portage defaults the key to true (`repository/config.py:1552`), but its `digest` path never signs (`digestgen.py:201`, `mf.write(sign=False)` — S0 control `LLM/evidence/02.944/ebuild-digest-unsigned-control.txt`), so only an explicit `true` requests a signature here. `PORTAGE_GPG_KEY` (fingerprint or key id) selects the key and `PORTAGE_GPG_DIR` the keyring; both arrive via the process environment (they are already phase-env passthrough in `portage-profile/src/phase_environ.rs:79-81`).

## fn read_existing
- The keep-decisions need the old entries, and a signed on-disk Manifest would fail `ManifestEntries::read` on its armor. Unsigned files take exactly the old path; signed ones drop armor lines by Portage's `_strip_sig` rule (only `^(AUX|MISC|DIST|EBUILD) ` lines kept, `ManifestTask.py:165-183`) and parse the survivors with `read`'s rules, keeping file-accurate line numbers for the foreign-tag refusal. (Portage would silently drop a foreign line here; the unsigned refusal is kept for consistency.)

## fn write_manifest_signed
- S1 shape, grounded in S0 (`LLM/evidence/02.944/`): the signed object is the per-package Manifest, clearsigned INLINE (`-----BEGIN PGP SIGNED MESSAGE-----` / `Hash: SHA256`, verifiable by plain `gpg --verify`, no `.sig` sidecar — Portage writes `<Manifest>.asc` and renames it over the Manifest, `ManifestTask.py:207-228`).
- Re-sign rule (`ManifestTask.py:232-244`, `ManifestTask._check_sig_key`): the first line decides — an on-disk Manifest already signed by this key over these entries is left untouched (byte-identical, mtime kept); a key mismatch or changed entries signs fresh, which replaces (hence strips) the stale signature. No `gpg --verify` trust requirement on the skip path beyond a successful verify + key-id match; an unverifiable file always falls through to a fresh sign.
- Key id comparison mirrors `_parse_gpg_key` (first all-uppercase-hex token of length 8/16/24/32/40 in the combined `gpg --verify` output) and `_normalize_gpg_key` (uppercase, strip `0X`, strip trailing `!`).
- An empty entry set on a thin repo keeps the unsigned removal (nothing to sign); a missing `PORTAGE_GPG_KEY` fails before any write with a message naming it and `PORTAGE_GPG_DIR`. A relative `PORTAGE_GPG_DIR` resolves against the repo root, an absolute one is honored as given, unset means gpg's own default.

## fn clearsign
- Thin wrapper over the system `gpg`, argv-mirroring `PORTAGE_GPG_SIGNING_COMMAND` (`cnf/make.globals:153`: `gpg --sign --digest-algo SHA256 --clearsign --yes --default-key KEY --homedir DIR`); the text rides on stdin and the signature returns on stdout, so the Manifest is only replaced by the caller's atomic write on success. No new crypto dependency, same as the binpkg verify path.
