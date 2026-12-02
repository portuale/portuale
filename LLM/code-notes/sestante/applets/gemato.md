# crates/sestante/src/applets/gemato/mod.rs
`gemato` read side (#859), after `docs/gemato.md` (GLEP 74). Files: `mod.rs` (commands, `hash`, `openpgp-verify*`), `verify.rs` (tree check), `manifest.rs` (parser), `sig.rs` (system `gpg`).

## fn run
- Exit 0 ok, 1 a check failed (also "top-level Manifest not found"), 2 usage, I/O, no `gpg` for a signed Manifest, or a writing command. `gpg-wrap` exits 2 "is not implemented"; `create` and `update` are in `create.rs` and `write.rs`.
- Deliberate differences: `-k` is "keep going" and `-K FILE` the key file, as in `docs/gemato.md` (the task text said `-k KEYRING`); without `-k` all checks still run but only the first failure is printed; `-j`, `-R`, `-W`, `--keyserver`, `--proxy`, `--timeout`, `--debug` are accepted and ignored (no refresh, no WKD: the `-K` keyring is imported as is and given ultimate trust); a signed top Manifest with no `gpg` is exit 2, never a silent pass (`-P` skips the check).

## fn hash
- Prints `DATA path size HASH value ...`, hash names sorted, path escaped as a Manifest writes it, `STDIN` for `-`. `-H`, `-h` and `--hashes` all name the hashes (the task text said `-h`, the doc `-H`); default `BLAKE2B SHA512` when none is given (gemato demands one). Names may be separated by blanks or commas.

## fn verify_one
- Top-level Manifest: the highest `Manifest` in the start directory or its parents, unless an `IGNORE` in it covers the start path, then the next one below. `-x` stops the climb and the walk at a device change. A file argument is checked alone.
- Steps: signature (only if the Manifest is signed; `-s` demands it, `-P` skips), then load the nested `MANIFEST` entries (each checked against its entry before it is read; compressed ones go through `gzip`/`bzip2`/`xz` as child processes, as sestante has no decompressor), then the walk for unlisted files (dot names and `IGNORE` paths skipped, symlinks followed, a loop is a finding), then every listed file under the start path (missing, size, each hash). `DIST` entries are never matched against the tree.
- Secure hashes are required when the top Manifest is signed, or with `--require-secure-hashes`; `--no-require-secure-hashes` turns it off. Every listed hash is checked in any case.
- Findings are sorted by path; `--json` is one object per finding then one summary object.

## fn parse (manifest.rs)
- Reads Manifest text, plain or clear-signed; the signature bytes are not checked here (that is `sig::Env`). States: plain, OpenPGP header, body, signature, after. Unsigned data before or after a signed block is a syntax error; in the body the cleartext escaping `- ` is undone.
- Tags: `TIMESTAMP`, `IGNORE`, `DATA`, `MANIFEST`, `DIST`, and the legacy `EBUILD`/`MISC`/`AUX` (the last gets `files/` prepended). A `DATA`/`MISC`/`EBUILD`/`AUX` entry is `Kind::Data`, `MANIFEST` is `Kind::Manifest`, `DIST` is `Kind::Dist` and is never matched against the tree.
- Paths are unescaped (`\xNN`, `\uNNNN`, `\UNNNNNNNN`; any other backslash is an error) and rejected when empty, absolute or containing `..`. Unknown tags, a bad size, a hash name without a value and a duplicate entry are errors. An entry with no checksum is accepted (size-only check): gemato does the same, GLEP 74 says "one or more checksums", so the strictness is an open decision (#902).
- `TIMESTAMP` must be `%Y-%m-%dT%H:%M:%SZ` (GLEP 74 "Modern Manifest tags"); gemato enforces it and sestante did not until the S0 review, which reported a malformed Manifest verified (#875). The writer emits exactly that (`create.rs`, `finish`).
- `DIST` takes any path here, including one with `/`; gemato rejects a directory path as a syntax error (#902).

## fn Env::new (sig.rs)
- Runs `gpg --batch --auto-check-trustdb --status-fd 1 --verify` and reads the status lines; all signatures must be `GOODSIG` with `TRUST_FULLY` or `TRUST_ULTIMATE`. `GNUPG` names another program. With `-K` the keys go into a temporary `GNUPGHOME` (mode 0700, agent killed and directory removed on drop).
- Not done: key refresh, WKD, the `-C`/`-c` writing options.

## fn decompress (verify.rs)
- `.gz` Manifests are decoded in process by `crate::gzip::decode` (flate2); `.bz2`, `.xz` and `.lzma` still go through the system tool.

## fn create::run (create.rs)
- One engine for `gemato create`, `gemato update` and `qmanifest -g`. The tree is planned in memory, children first (a parent lists the final bytes of nested Manifests), the top Manifest last; files are written only when the whole plan worked, each as a dot temp file in its own directory plus a rename. A failed signature or a syntax error in an existing Manifest (update) writes nothing.
- Line render, atomic write and hash-list read are `portage_fetch::manifest_write` (S1 of the shared-writer slice): `entry_line` for `MANIFEST`/`DATA`/`DIST`/legacy lines with gemato's escaped path, `write_atomic` for the queued writes, `layout_hashes` re-exported so `qmanifest -g` is untouched. The crate edge is sestante→portage-fetch only; caller-visible error texts are unchanged.
- Which directories get a Manifest: the profile rules of `docs/gemato.md`; on `update` also every directory that already holds a `Manifest*` file. A directory reached through a link that leaves the tree never gets one, so nothing outside the named tree is written. Dot names and `IGNORE` paths are skipped, links are followed, a loop is an error.
- Layout of a Manifest: `TIMESTAMP` (top, with `-t` or when one existed), `IGNORE` lines, `MANIFEST` entries, file entries sorted by path, `DIST` entries; hash names sorted. `old-ebuild` writes `EBUILD`/`MISC`/`AUX` in package directories and never compresses there. Only gzip is written (`-C gz`); a Manifest that changes format has the old file removed.
- `create` takes only `DIST` lines from an existing Manifest; `update` also keeps its `IGNORE` lines and, with `-i`, reuses an entry when the file is not newer than the top `TIMESTAMP` and its size and hash names match. Unchanged Manifests are not rewritten unless `-f`; a top Manifest with a `TIMESTAMP` always is.
- `update` must name the top-level directory (a path below a Manifest is refused: its parents would go stale). `-s [-k KEY]` signs with the system `gpg`; `update` without `-s` on a signed tree warns that the signature is gone. Not done: `-C` other than gz, key refresh, `gpg-wrap`.
