# crates/sestante/src/applets/qmanifest.rs
`qmanifest` check side (#859). Reads Manifest2 files (GLEP 74): types MANIFEST, DATA, EBUILD, MISC, AUX (a file in `files/`), IGNORE, DIST, TIMESTAMP.

## fn run
- Exit 0 clean, 1 findings, 2 usage/I/O/unimplemented. `-p/--passphrase` exits 2 (sign with a key gpg-agent can unlock); `-s` without `-g` exits 2.
- Deliberate differences from portage-utils 0.97.1: `-c/--check` accepted (check is the only mode); `-d` keeps its original meaning (arguments are directories, read only), it is not refused; `--distdir DIR` is new and checks DIST entries against files present there (a missing distfile is not an error); no `layout.conf` requirement (the original answers "verification must be done on a full tree" for a thin tree; here a tree with no top Manifest has each `cat/pkg/Manifest` checked on its own); every hash `bytes_hex_digest` knows is checked (MD5, SHA1, RMD160, SHA256/512, SHA3, BLAKE2B/S, WHIRLPOOL), the original reports WHIRLPOOL and anything else as unsupported; no "missing hash" check against `manifest-hashes`; no timing in the summary line.
- Signature: the first PGP-signed Manifest met is verified with `portage_binpkg::verify_clearsigned_text` and the binpkg keyring settings (`BINPKG_GPG_VERIFY_GPG_HOME`, default `/etc/portage/gnupg`; the trust database must exist because the command runs `--no-auto-check-trustdb`). A refused signature prints `bad signature` and exits 1; a missing keyring directory or a missing gpg prints `signature not checked` and exits 2, never a silent pass. Only one signature is checked per target (the top Manifest is met first); nested Manifests are covered by the digest chain.
- `Manifest.gz` / `Manifest.files.gz` are read in process through `crate::gzip::decode` (flate2, pure Rust, concatenated members accepted); data that is not gzip is a finding `bad gzip data`. Only `.gz` is read; the original does the same.

## fn check_manifest
- The "file not listed in Manifest" check runs only for a Manifest that has a non-DIST entry (thick). It walks the directory, skipping dot names, the directory's own Manifest and the directories of nested MANIFEST entries (their own Manifest covers them). IGNORE covers a file or a whole directory.
- Entry paths that are absolute or contain `..` are refused.

## fn generate
- `-g [-s KEY] repo|dir...` writes through `gemato::create` (profile `ebuild`, compress at 128 bytes, `TIMESTAMP`, a fresh tree, `DIST` lines of existing Manifests kept, so a thin tree becomes thick). The tree must be named: with no argument it exits 2 rather than writing into the main repository.
- Hashes come from `manifest-hashes` in `metadata/layout.conf`, else `BLAKE2B SHA512` (the original refuses a tree without the file). Deliberate difference: the layout is the standard nested `Manifest`/`Manifest.gz` tree, not the original's `Manifest.files.gz` scheme, so `qmanifest` and `gemato verify` both read it.
- `-s KEY` clear-signs the top Manifest with the system `gpg` (`--local-user KEY`); insecure hashes (MD5, SHA1) are refused when signing.
