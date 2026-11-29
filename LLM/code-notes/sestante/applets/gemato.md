# crates/sestante/src/applets/gemato/mod.rs
`gemato` read side (#859), after `docs/gemato.md` (GLEP 74). Files: `mod.rs` (commands, `hash`, `openpgp-verify*`), `verify.rs` (tree check), `manifest.rs` (parser), `sig.rs` (system `gpg`).

## fn run
- Exit 0 ok, 1 a check failed (also "top-level Manifest not found"), 2 usage, I/O, no `gpg` for a signed Manifest, or a writing command. `create`, `update`, `gpg-wrap` exit 2 "is not implemented yet (it writes)".
- Deliberate differences: `-k` is "keep going" and `-K FILE` the key file, as in `docs/gemato.md` (the task text said `-k KEYRING`); without `-k` all checks still run but only the first failure is printed; `-j`, `-R`, `-W`, `--keyserver`, `--proxy`, `--timeout`, `--debug` are accepted and ignored (no refresh, no WKD: the `-K` keyring is imported as is and given ultimate trust); a signed top Manifest with no `gpg` is exit 2, never a silent pass (`-P` skips the check).

## fn hash
- Prints `DATA path size HASH value ...`, hash names sorted, path escaped as a Manifest writes it, `STDIN` for `-`. `-H`, `-h` and `--hashes` all name the hashes (the task text said `-h`, the doc `-H`); default `BLAKE2B SHA512` when none is given (gemato demands one). Names may be separated by blanks or commas.

## fn verify_one
- Top-level Manifest: the highest `Manifest` in the start directory or its parents, unless an `IGNORE` in it covers the start path, then the next one below. `-x` stops the climb and the walk at a device change. A file argument is checked alone.
- Steps: signature (only if the Manifest is signed; `-s` demands it, `-P` skips), then load the nested `MANIFEST` entries (each checked against its entry before it is read; compressed ones go through `gzip`/`bzip2`/`xz` as child processes, as sestante has no decompressor), then the walk for unlisted files (dot names and `IGNORE` paths skipped, symlinks followed, a loop is a finding), then every listed file under the start path (missing, size, each hash). `DIST` entries are never matched against the tree.
- Secure hashes are required when the top Manifest is signed, or with `--require-secure-hashes`; `--no-require-secure-hashes` turns it off. Every listed hash is checked in any case.
- Findings are sorted by path; `--json` is one object per finding then one summary object.

## fn Env::new (sig.rs)
- Runs `gpg --batch --auto-check-trustdb --status-fd 1 --verify` and reads the status lines; all signatures must be `GOODSIG` with `TRUST_FULLY` or `TRUST_ULTIMATE`. `GNUPG` names another program. With `-K` the keys go into a temporary `GNUPGHOME` (mode 0700, agent killed and directory removed on drop).
- Not done: key refresh, WKD, the `-C`/`-c` writing options.

## fn decompress (verify.rs)
- `.gz` Manifests are decoded in process by `crate::gzip::decode` (flate2); `.bz2`, `.xz` and `.lzma` still go through the system tool.
