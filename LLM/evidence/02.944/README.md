# 02.944 S0 — signed package Manifest (Portage shape for S1)

Method (2026-12-01, host Portage 3.0.83): scratch repo `repo944` (thick,
`sign-manifests = true` in `metadata/layout.conf`, one EAPI 8 ebuild, DIST
file present in scratch DISTDIR), test RSA key generated into a scratch
GNUPGHOME (`Wave0 Test Key <wave0-944@test.invalid>`,
`E77CC7F14E85877C0BA313198DA3FA6BF449B727`, no passphrase; secret key never
leaves `/tmp/opencode/wave0-e/s0/gnupg`). Isolation: scratch DISTDIR /
PORTAGE_TMPDIR, `egencache --config-root <scratch>` with a repos.conf
pointing only at the scratch repo. Host `/etc/portage` untouched.

## Files in this dir

- `signed-Manifest.txt` — the package Manifest after signed
  `egencache --update-manifests` (command in `egencache-run.txt`, rc 0).
- `gpg-verify.txt` — `gpg --verify` over it: Good signature, rc 0.
- `egencache-run.txt` — exact egencache command + empty stdout/stderr, rc 0.
- `ebuild-digest-unsigned-control.txt` — host `ebuild ... digest` on the
  SAME `sign-manifests = true` repo writes a PLAIN Manifest (no PGP header):
  `ebuild digest` never signs (`digestgen.py` calls `mf.write(sign=False)`).
- `pmtest-pin-capture.txt` — the S1 cross-implementation pin pair
  (`2pmtest/fixtures/manifest-signed/`): host `egencache
  --update-manifests --sign-manifests=y` over the pmtest `p863digest`
  fixture, with the test key's public half vendored and its secret half
  kept out of both trees.
- `portage-cross-read.txt` — a Manifest portuale signed, read by real
  Portage 3.0.83 `ebuild ... fetch` (digests from the signed file, rc 0).

## Recorded oracle fact (what S1 needs)

- **Signed object: the per-package Manifest** (`<repo>/<cat>/<pkg>/Manifest`;
  `ManifestTask._manifest_path = repo_config.location/cp/Manifest`,
  `_parallel_manifest/ManifestTask.py:43-45`).
- **Shape: clearsign INLINE** — the signing command
  (`PORTAGE_GPG_SIGNING_COMMAND`, host make.globals =
  `gpg --sign --digest-algo SHA256 --clearsign --yes
  --default-key "${PORTAGE_GPG_KEY}" --homedir "${PORTAGE_GPG_DIR}" "${FILE}"`)
  writes `<Manifest>.asc`, which is then RENAMED over the Manifest
  (`ManifestTask._gpg_proc_exit`, `ManifestTask.py:207-228`). The file on
  disk starts with `-----BEGIN PGP SIGNED MESSAGE-----` / `Hash: SHA256`
  and verifies with plain `gpg --verify <Manifest>` (no detached `.sig`,
  no separate signature file; repository-level gemato signing is a different
  tool/path and NOT what `digest`/`egencache --update-manifests` produces).
- **Re-sign rule** (`_need_signature`, `ManifestTask.py:232-244`): an
  unmodified Manifest is re-signed only if its first line lacks
  `_PGP_HEADER = b"BEGIN PGP SIGNED MESSAGE"`; if `--gpg-key` names a key
  different from the existing signature (`_check_sig_key`), the old
  signature lines are stripped (`_strip_sig`: only `^(AUX|MISC|DIST|EBUILD) `
  lines kept, `ManifestTask.py:38,168-...`) and it is re-signed. Live proof:
  a second signed run left the file byte-identical with unchanged mtime.
- Product-code note for S1 (from the plan, confirmed in code): the tree's
  proven OpenPGP path is verification-only (`portage-binpkg/src/gpg.rs`);
  signing exists only in tests — S1 must add a thin `gpg_sign` wrapper and
  gate on the repo's `sign-manifests` key; unsigned path stays
  byte-identical (control file above).
