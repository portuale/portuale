# 02.941 S0 — exact hash-name list Portage 3.0.83 accepts

Method (2026-12-01, host Portage 3.0.83, `ebuild --version`): scratch repo
`repo941` (thick, `repo-name = repo941`, `masters =` empty, one EAPI 8 ebuild
with a DIST file present in scratch DISTDIR, an AUX `files/p.patch`, a MISC
`metadata.xml`), run on SCRATCH copies with
`DISTDIR=$S/distfiles-* PORTAGE_TMPDIR=$S/tmp-*` and otherwise default host
FEATURES (strict on). The repo is picked up via bin/ebuild's automatic
`PORTDIR_OVERLAY` append (`Appending ... to PORTDIR_OVERLAY...`); host
`/etc/portage` untouched.

## Files in this dir

- `layout.conf` — the 4-name layout used for the main run.
- `host-digest-4hashes.Manifest.txt` — `ebuild ... digest` (rc 0) with
  `manifest-hashes = "SHA256 WHIRLPOOL BLAKE2B SHA512"`: every entry carries
  all four hashes.
- `host-digest-10hashes.Manifest.txt` — `ebuild ... digest` (rc 0) with
  `manifest-hashes = "MD5 SHA1 SHA256 SHA512 RMD160 WHIRLPOOL BLAKE2B BLAKE2S
  SHA3_256 SHA3_512"`: the DIST line carries all ten names (sorted
  BLAKE2B BLAKE2S MD5 RMD160 SHA1 SHA256 SHA3_256 SHA3_512 SHA512 WHIRLPOOL).
- `portuale-digest-refusal.txt` — same-layout run of
  `MAIN/target/release/portuale ebuild <ebuild> digest` (rc 1, no Manifest
  written): `!!! unsupported Manifest hash "SHA256": portuale computes only
  BLAKE2B and SHA512`.

## Recorded oracle fact (what S1 needs)

The EXACT hash-name list Portage accepts on this host is the 10 names above
(plus the `size` pseudo-entry, never named in layout). Source:
`3rdparty/portage/lib/portage/checksum.py` (`hashfunc_map` /
`get_valid_checksum_keys`, `hashfunc_keys:181`): MD5 SHA1 SHA256 SHA512 always
(from hashlib), plus RMD160 WHIRLPOOL BLAKE2B BLAKE2S SHA3_256 SHA3_512 when
hashlib provides them. On this host `hashlib.new('whirlpool')` FAILS but
WHIRLPOOL is still accepted via the bundled fallback
(`portage.util.whirlpool`, `checksum.py:158-168`); RMD160 comes from hashlib.
Live proof: the 10-hash Manifest in this dir.

Name handling rules (live + code):
- `manifest-hashes` is uppercased and split (`repository/config.py:1609`);
  unknown names (probed: `FOO256`) are NOT fatal: layout parse emits a
  `DeprecationWarning` (`config.py:1631-1650`, invisible under the default
  warning filter in `ebuild` output) and `Manifest.__init__`
  (`manifest.py:147-170`) intersects with `get_valid_checksum_keys()`,
  silently dropping them — the FOO256 run wrote BLAKE2B+SHA256 only, rc 0.
- Unknown `manifest-required-hashes`-only entries warn (`SyntaxWarning`,
  `config.py:1583-1601`) and are defaulted to match.
