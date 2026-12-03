# Backlog 892 rework — `gemato hash`: `-H` is mandatory

Date: 2026-12-03
Branch: `sestante/backlog-882-921` (both repos; no commit made)
Scope: `crates/sestante/src/applets/gemato/mod.rs` (`hash` only),
`crates/sestante/tests/gemato.rs` (hash tests only), `docs/gemato.md`
(hash row only), `LLM/code-notes/sestante/applets/gemato.md` (hash section).

Owner decision: the hash default is empty unless a profile defines one,
agreeing with #899. The #892 `BLAKE2B SHA512` fallback for `gemato hash`, and
its "matches create/update's fallback" rationale, are superseded.

## gemato 20.15 with no `-H`

Version: `python3 -c 'import gemato; print(gemato.__version__)'` → **20.15**;
source `/usr/lib/python3.14/site-packages/gemato/cli.py`, read 2026-12-03;
probes ran `/usr/bin/gemato` (same 20.15).

`HashCommand` (`cli.py:527-564`) has **no profile option**:

- `paths` is `nargs='*', default=['-']` (`cli.py:534-537`) and `parse_args`
  stores it unchanged (`cli.py:542-546`).
- `-H/--hashes` is `required=True` (`cli.py:538-540`).

So a bare `gemato hash` is an **argparse usage error**, before any input is
read: exit **2**, empty stdout, and on stderr the usage block plus

```
gemato hash: error: the following arguments are required: -H/--hashes
```

Probes (scratch dir `/var/tmp/g892probe`, removed):

| command | rc | output |
|---|---|---|
| `printf abc \| gemato hash` | 2 | usage + required-`-H` error on stderr |
| `gemato hash f.txt` (no `-H`) | 2 | the same |
| `printf abc \| gemato hash -H SHA512` | 0 | `STDIN - 3 SHA512 ddaf35…` |
| `printf abc \| gemato hash -H SHA512 -` | 0 | the same `STDIN -` row |
| `gemato hash -h` | 0 | help on stdout, empty stderr |

The `--hashes must be specified if not implied by --profile` wording belongs
to `create`/`update` only (`cli.py:504-508`, `cli.py:427-431`), not to
`hash`: `hash` never builds a profile loader. The faithful mapping of "empty
unless a profile defines one" is therefore argparse's required-option
refusal, which is what sestante now prints (in its one-line `gemato: …` error
form) with exit 2, matching gemato's own exit here.

## Red

`crates/sestante/tests/gemato.rs`:

- Removed `hash_without_hashes_uses_blake2b_and_sha512` (it pinned the deleted
  default).
- Added `hash_requires_hashes`: piped stdin with no `-H` and a real path with
  no `-H` both exit 2, print nothing on stdout, and print exactly
  `gemato: the following arguments are required: -H/--hashes`. Its docstring
  cites `cli.py:531-540`.
- `hash_defaults_to_standard_input` kept: `hash -H SHA512` with no `FILE`
  still hashes standard input and prints `STDIN - 3 SHA512 …` (`cli.py:534-537`,
  `cli.py:554-564`).
- `hash_dash_reads_standard_input` kept: explicit `-` with `-H` given still
  yields the `STDIN -` row beside a `DATA` row (`cli.py:554-564`).
- `hash_dash_h_prints_usage` kept unchanged (`-h`/`--help`, `cli.py:708-724`).

Against the old code the new test failed with rc 0 and a
`STDIN - 3 BLAKE2B … SHA512 …` line, confirming the stale default.

## Green

`fn hash` (`crates/sestante/src/applets/gemato/mod.rs`):

- `p.value(&["H", "hashes"])` is now required; when absent the command returns
  `fail(err, "the following arguments are required: -H/--hashes")` (exit 2)
  before touching stdin or the filesystem.
- `USAGE`'s hash line is now `hash -H HASHES [FILE...]` (was
  `[-H HASHES]`).
- The doc comment says `-H` is required and why.
- The `-h` help path is still checked first, so `gemato hash -h` exits 0.

No other hash behaviour changed: the `STDIN -`/`DATA` row shape, escaping,
JSON shape and sorted names are untouched. No files are written.

## Docs and notes

- `docs/gemato.md` hash row: the `-H` in the synopsis is now stated as
  mandatory, with "`hash` has no profile to imply a set". No other row was
  edited.
- `LLM/code-notes/sestante/applets/gemato.md` `## fn hash`: the "kept
  `BLAKE2B SHA512` default / removes no capability / matches create/update"
  paragraph is replaced by the mandatory-`-H` rule with `cli.py:538-540`, the
  argparse wording, exit 2, and a note that the old default is gone and now
  agrees with `create`/`update`.
- `python3 LLM/tools/code_notes_index.py --check` → `INDEX.md: up to date`
  (not written).

## Verification

- `cargo fmt --check` → clean.
- `cargo clippy --release --all-targets` → rc 0, no warnings (scope log
  `/tmp/opencode/s892r-clippy.log`, empty).
- `cargo test --release -p sestante --test gemato` → 37 passed, 0 failed.
- `cargo test --release -p sestante` → 48 targets, 691 passed, 0 failed,
  doc-tests 0 (scope log `/tmp/opencode/s892r-test.log`).
- Probes of `target/release/sestante` beside gemato 20.15: no `-H` (with or
  without a file) prints `gemato: the following arguments are required:
  -H/--hashes`, rc 2; `-H SHA512` with piped stdin prints the identical
  `STDIN - 3 SHA512 ddaf35…` row, rc 0; `-h` prints usage, rc 0.
- `python3 LLM/tools/check_links.py docs/gemato.md` → 0 broken links.
  `python3 LLM/tools/doc_status_check.py` → 39 violations, all pre-existing in
  `LLM/backlog-tasks.md` (not touched here).
- Not run: full workspace `cargo test --release`, the pmtest suite, L0/L1
  beds. No merge path changed, and the pmtest suite has no `gemato hash` case
  (checked with `grep`).

## Differences noticed (not changed)

- `gemato hash --hashes ''` is accepted by gemato 20.15: it prints
  `STDIN - 3` (no hash pairs), rc 0. sestante's `hash_names` still refuses an
  empty list with `gemato: no hash named`, exit 2. Pre-existing and outside
  the default-hash question; recorded here rather than changed.

## Inconsistencies noticed

- The #892 report said the `BLAKE2B SHA512` default was "documented in
  `docs/gemato.md`"; the file only showed `-H HASHES` in the synopsis and
  never stated a default. The hash row now says `-H` is mandatory, which
  matches both gemato and the code.
- `LLM/code-notes/sestante/applets/gemato.md` line 10 still records that older
  sestante treated `-h` as a hash alias (history, left as is).

Status: DONE
