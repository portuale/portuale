# crates/portage-repo/src/manifest_settings.rs
The `Manifest` keys of a repo's `metadata/layout.conf`.

## module
- Portage `parse_layout_conf` (`repository/config.py:1516`); this module reads only the Manifest family and gives every key its Portage "absent" default.

## struct ManifestSettings
- `thin`: `thin-manifests`, default false (`repository/config.py:1554`).
- `use_manifests`: the `use-manifests` policy's only disabling value is `false` (`repository/config.py:1558-1561`, where `strict` is the default policy and only `disable-manifest` stops writing).
- `hashes`: `manifest-hashes`, default `BLAKE2B SHA512` (`const.py:266`, `MANIFEST2_HASH_DEFAULTS`); names are upper-cased so a lower-case layout.conf entry compares equal to the portage-fetch table.
- `sign_manifests`: `sign-manifests` is opt-in here (default false) although Portage defaults the layout key to true (`repository/config.py:1552`), because Portage's own `digest` never signs: `digestgen.py:201` calls `mf.write(sign=False)` (S0 control `LLM/evidence/02.944/ebuild-digest-unsigned-control.txt`), so an unconditional true would change every repo's `ebuild digest` bytes. Only an explicit `true` requests a signature; the consumer is `crates/portuale/src/ebuild_digest.rs` (`## fn write_manifest_signed`).

## fn manifest_settings
- Reads through `crate::repo_config::parse_layout_conf` from the repo root the caller passes (the package's own, never the process cwd); a missing or empty `layout.conf` yields every default above.
- `is_true` matches `value.eq_ignore_ascii_case("true")` like Portage's `.lower() == "true"`, so `True`/`TRUE` also sign; `no`/`1` do not (Portage's layout parser normalizes only case).
