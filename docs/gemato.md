# gemato: what it is and how it works

gemato is the reference tool for the **full-tree Manifest** scheme of
[GLEP 74](glep/glep-0074.rst): it checks that a directory tree (usually the
ebuild repository) is exactly what its Manifest files say, and that the
top-level Manifest was signed by a key we trust. It can also create and update
Manifest trees. This note was written from reading gemato 20.15 (a Python
program, GPL-2.0-or-later in its `pyproject.toml` and `COPYING`, although its
README says "2-clause BSD"; we treat it as GPL: behaviour read, nothing
copied). Portage calls it when `sync-rsync-verify-metamanifest` is on, so a
repository that is synced over rsync is verified with the rules below.

The sestante applet `gemato` (backlog item 859) will follow this note; the
read-only commands first.

## Why a second Manifest scheme

The classic Manifest (GLEP 44, "Manifest2") only covers one package directory:
the ebuilds, `files/`, and the distfiles (`DIST`). Nothing proved that the
*set* of packages, the eclasses, `profiles/` or `metadata/` was complete or
unmodified. A full-tree Manifest lists every file of the tree, nests through
`MANIFEST` entries, and the top-level one carries an OpenPGP signature. One
signature then covers the whole tree.

## Commands

| Command | What it does |
|---|---|
| `gemato verify [PATH...]` | Find the top-level Manifest above `PATH`, verify the signature, then verify the tree under `PATH` against all nested Manifests. Default path `.`. |
| `gemato create -p PROFILE\|-H HASHES [PATH...]` | Write a new Manifest tree at `PATH`. A hash list is mandatory unless the profile implies one; `default` does not. |
| `gemato update -p PROFILE\|-H HASHES [PATH...]` | Bring an existing tree's Manifests up to date: new files added, entries for missing files removed, changed files re-hashed. Same `-H` rule as `create`. |
| `gemato hash -H HASHES [FILE...]` | Print Manifest-style `DATA path size HASH value ...` lines; with no `FILE`, or for `-`, hash standard input and print `STDIN - size HASH value ...`. `-H` is mandatory: `hash` has no profile to imply a set. |
| `gemato openpgp-verify [--no-require-all-good] [-K KEY] [FILE...]` | Check the OpenPGP clear signature of files; with `--no-require-all-good` one good and trusted signature is enough. |
| `gemato openpgp-verify-detached [--no-require-all-good] [-K KEY] SIG DATA` | Check a detached signature; `DATA` is read from standard input when it is `-`. |
| `gemato gpg-wrap [-K KEY] CMD...` | Run `CMD` with `GNUPGHOME` set to the private keyring gemato built from `KEY`. Needs `-K`. |

Options shared by the tree commands: `-j N` parallel jobs (a positive
integer; the work is serial), `-x` refuse to cross a filesystem boundary,
`--require-secure-hashes` / `--no-require-secure-hashes`, `-q`, `--debug`.

`verify`: `-k` keep going and report every failure (default: stop at the first),
`-P` do not verify the OpenPGP signature, `-s` fail unless the top-level
Manifest is signed.

`create` / `update`: `-H` hashes, `-p` profile, `-s` / `-S` force or forbid
signing, `-k ID` signing key, `-c N` compress Manifests of at least N bytes,
`-C FORMAT` compression format (`gz`, `bz2`, `xz`, `lzma`; default `gz`),
`-f` rewrite all Manifests even if unchanged,
`-t` add a `TIMESTAMP` entry. `update -i` is incremental (see below).

OpenPGP options: `-K FILE` use only the keys in that file (an isolated keyring,
see "Trust"), `-R` do not refresh keys, `-W` do not try WKD, `--keyserver URL`,
`--proxy`, `--timeout SECONDS` (default 180). `--no-require-all-good`
(`openpgp-verify` and `-detached`) accepts one good and trusted signature
when a file has several; a bad signature still fails.

Exit status: 0 verified, 1 any verification failure (also "top-level Manifest
not found"), otherwise an exception ends the run with a message.

## The Manifest file format

One entry per line, fields separated by whitespace:

```
TIMESTAMP 2026-11-29T10:00:00Z
IGNORE distfiles
MANIFEST app-shells/Manifest.gz 4812 BLAKE2B <hex> SHA512 <hex>
DATA     profiles/arch.list 1021 BLAKE2B <hex> SHA512 <hex>
DIST     foo-1.0.tar.xz 123456 BLAKE2B <hex> SHA512 <hex>
```

- **`DATA path size HASH value ...`** a regular file; the path is relative to
  the directory of the Manifest that holds the entry.
- **`MANIFEST path size ...`** a nested Manifest. It is itself verified against
  this entry before its own entries are trusted (compressed Manifests are
  checked in their compressed form).
- **`IGNORE path`** a path (file or directory, recursively) the tree is allowed
  to have without an entry. Used for `distfiles`, `packages`, `local`,
  `lost+found`, `timestamp*` and similar.
- **`DIST name size ...`** a distfile; the name is a plain file name (a `/`
  is a syntax error). Not a local file of the tree, so it is never matched
  against a tree path (used by Portage when fetching).
- **`TIMESTAMP ISO8601Z`** the time of the last update; a single value.
- **Legacy tags**, read as `DATA`: `EBUILD` and `MISC` (same fields) and `AUX`
  (the path is relative to `files/`, so `AUX foo.patch` means `files/foo.patch`).
- A file entry has at least `size` and normally at least one hash; hashes are
  `NAME value` pairs. GLEP 74 asks for "one or more checksums", but gemato and
  sestante accept an entry with none and then check the size alone. A hash
  name without a value is a syntax error.
- Paths are relative and non-empty. Whitespace, control characters and `\`
  inside a name are written as `\xNN`, `\uNNNN` or `\UNNNNNNNN`; any other use
  of `\` is a syntax error. Writing sorts the hash names.
- A line with an unknown tag, a bad number or a stray `-----` OpenPGP marker is
  a syntax error.
- **Signed form:** the whole file may be an OpenPGP cleartext-signed message
  (`-----BEGIN PGP SIGNED MESSAGE-----` ... `-----END PGP SIGNATURE-----`).
  Data lines before the signed block, or after the signature, are rejected
  ("unsigned data"); lines in the signed block may be dash-escaped (`- `).
  A nested Manifest can also be signed; GLEP 74 allows the signature
  verification to be omitted because the signed top-level Manifest already
  covers it.
- **Compression:** a Manifest may be `Manifest`, `Manifest.gz`, `.bz2`, `.lzma`
  or `.xz`. The top-level Manifest is found uncompressed; nested ones are
  checked against their `MANIFEST` entry before they are decompressed, which is
  what keeps a decompression bomb from being opened.

Hash names understood: `MD5 SHA1 SHA256 SHA512 RMD160 WHIRLPOOL BLAKE2B BLAKE2S
SHA3_256 SHA3_512`, plus the file size. An entry whose hashes the local Python
cannot compute fails with "unsupported hash". **Secure hashes:** everything but
`MD5` and `SHA1`. If the top-level Manifest is signed (or is going to be), gemato
requires at least one secure hash on every entry it verifies and refuses to
write entries with an insecure hash; every listed hash is still checked.
`--no-require-secure-hashes` turns that off.

## What `verify` checks, step by step

1. **Locate the top-level Manifest.** Start at `PATH`, look for a `Manifest`,
   then walk up to the parents. The highest `Manifest` that is found wins,
   unless an `IGNORE` entry in it covers the starting path (then the last one
   found below it is used). Without `-x` filesystem boundaries are crossed. No
   Manifest means "Top-level Manifest not found" and exit 1.
2. **Check the signature** of the top-level Manifest with the OpenPGP
   environment (below). `-s` demands that one exists.
3. **Walk the tree** under `PATH` (symlinks followed; a directory that is its
   own ancestor through a link is "symlink loop"; with `-x` leaving the
   filesystem is an error). For each directory it takes the entries of the
   Manifests that cover it. For each entry:
   - the file must exist, have the listed size and every listed hash;
   - a `MANIFEST` entry is verified and then loaded so its own entries apply to
     its subtree;
   - an `IGNORE` entry stops the walk below that path.
4. **Stray files.** Every file in the tree with no entry is a failure, with the
   exceptions: names starting with `.` are skipped (files and directories) and
   the top-level Manifest itself has no entry.
5. **Missing files.** An entry whose file does not exist is a failure.
6. By default the first failure is raised; with `-k` all are reported and the
   exit status is 1.

A path entry can fail four ways, reported as a list of `(what, expected, got)`:
the file is missing, it should not exist, the `__size__` differs, or one named
hash differs.

## Profiles (create / update)

`create` and `update` need to know what a "normal" tree looks like. A profile
decides which directories get a Manifest of their own, which `IGNORE` lines a
new top-level Manifest starts with, the entry type for new files and when to
compress a Manifest.

- **`default`**: nothing special, all files are `DATA`, only the top-level
  Manifest exists, Manifests above the compress watermark are compressed
  (except the top-level one). It implies no hash set, so `-H` is required.
- **`ebuild`**: for an ebuild repository. Default hashes `BLAKE2B SHA512`,
  entries sorted, compress at 128 bytes with gzip. A directory gets its own
  Manifest if it holds `metadata.xml`, or is a top-level directory with
  subdirectories (categories, `metadata`, `profiles`), or is `eclass`,
  `licenses`, `metadata`, `profiles`, or is a package directory (has an
  `.ebuild`), or one of `metadata/{dtd,glsa,md5-cache,news,xml-schema}`, or a
  per-category directory under `metadata/md5-cache`. New top-level Manifests
  start with `IGNORE distfiles`, `local`, `lost+found`, `packages`; a new
  `metadata/Manifest` ignores `timestamp`, `timestamp.chk`, `timestamp.commit`,
  `timestamp.x`; `metadata/{dtd,glsa,news,xml-schema}` ignore `timestamp.chk`
  and `timestamp.commit`.
- **`old-ebuild`**: as `ebuild`, but keeps the Manifest2 tags for package
  directories (`EBUILD` for `.ebuild`, `MISC` for `metadata.xml`, `AUX` for
  `files/`) and never compresses a Manifest in a package directory.

`update` adds new files, drops entries for files that are gone, re-hashes the
rest and rewrites only the Manifests that changed (`-f` rewrites all). It also
finds Manifests that exist on disk but have no `MANIFEST` entry and registers
them. With `-t` a `TIMESTAMP` is written (full-tree runs only); an existing
`TIMESTAMP` is refreshed anyway. **`update -i`** (full-tree only, needs an
existing `TIMESTAMP`) re-checks only files whose mtime is newer than that
timestamp: only safe where mtimes can be trusted (not after `rsync --times`).

## Trust: how the signature is checked

gemato drives the `gpg` program (GnuPG 2.2+); `GNUPG` and `GNUPGCONF` override
the program names. Two environments:

- **System** (no `-K`): the user's own keyring and trust settings.
- **Isolated** (`-K FILE`): a throwaway `GNUPGHOME` in a temp directory with its
  own `gpg-agent` (killed on exit). The keys from `FILE` are imported and given
  ultimate ownertrust. Because the keys are always freshly refreshed (unless
  `-R`) this is how revoked or expired keys get noticed. Refresh tries **WKD**
  first (the `https://DOMAIN/.well-known/openpgpkey/hu/<z-base-32 SHA-1 of
  the lower-cased local part>` URL for each key's e-mail, needing the Python
  `requests` module), and falls back to `gpg --refresh-keys` against the
  keyserver (`--keyserver` overrides). Keys that WKD hands back unexpectedly are
  deleted again.
- Verification runs `gpg --batch --auto-check-trustdb --status-fd 1 --verify`
  and reads the machine status lines. With several signatures all of them must
  be good and trusted (`require_all_good`); otherwise one good one is enough.

A signature has a status `GOOD`, `BAD`, `EXPIRED`, `NO_PUBLIC_KEY`, `ERROR`,
`EXPIRED_KEY` or `REVOKED_KEY`, a validity flag, a trust flag, the primary key
and signing subkey fingerprints, the signature time and the key expiry.
Failures are separate exception kinds: bad or unknown signature, expired key,
revoked key, untrusted key, and "cannot sign" for creation. `verify` prints
the signature details at info level.

The source also has a `PGPyEnvironment` (pure Python, verification only), but
the command line never selects it: every command uses `gpg`, and without it
signature work stops with "install gpg".

## Things worth knowing

- gemato does **not** read `layout.conf`; the hash set comes from `-H` or the
  profile (the `ebuild` profile's default hashes are a hard-coded copy of what
  `layout.conf` said in 2017).
- A **thin** tree (what this host's `gentoo` repository is: only per-package
  `Manifest` files with `DIST` lines, no top-level one) is not a full-tree
  Manifest; `gemato verify` would treat the highest per-package Manifest it
  finds as the "top", which proves nothing about the rest. That is also why
  portage-utils' `qmanifest` refuses a thin tree.
- Parallelism was removed in 20.x because of deadlocks: `-j` is accepted and
  must be a positive integer, but the work is serial.
- Cross-filesystem and symlink-loop checks exist because the tree is walked
  with links followed; keep that in mind when verifying a tree reached through
  a link.
- A modified or newly added file in the tree fails verification even if it is
  harmless; `IGNORE` is the way to allow it, and only the signer can add one.

## Where it lives in portuale

| Piece | Where |
|---|---|
| Digests of Manifest entries, GPG clear-sign check for binpkgs | `crates/portage-binpkg` (`digest.rs`, `gpg.rs`) |
| `qmanifest` (read side: tree check and signature of the top Manifest) | `crates/sestante/src/applets/qmanifest.rs` |
| Specification | [`glep/glep-0074.rst`](glep/glep-0074.rst) |

## Sestante's output and exit status

sestante's `gemato` follows this note's rules but prints less and keeps its
own exit codes: 0 ok, 1 a check failed, 2 usage, I/O or a failed write.
`verify` prints the findings and one summary line, not gemato's INFO log with
the Manifest timestamp and signature details; `openpgp-verify` prints one line
per file with the verdict and the signer; `create` and `update` print what
changed (written, unchanged, hashed, reused) instead of a duration.
`-h`/`--help` prints one shared usage and exits 0 on every implemented
command. `update` refuses a directory below the top Manifest, where gemato
would refresh that subtree alone (its tree still verifies); `gpg-wrap` is
still refused. The per-command decision table, with gemato's `file:line`
citations, is in
[`../LLM/code-notes/sestante/applets/gemato.md`](../LLM/code-notes/sestante/applets/gemato.md).
