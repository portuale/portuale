# Backlog 892 — sestante `gemato hash`: stdin by default, `STDIN -`, `-h`

Date: 2026-12-03
Branch: `sestante/backlog-882-921` (both repos; no commit made)
Scope: `crates/sestante/src/applets/gemato/mod.rs`,
`crates/sestante/tests/gemato.rs`,
`LLM/code-notes/sestante/applets/gemato.md`, `docs/gemato.md`.

## Grounding (gemato 20.15 and GLEP 74)

Version: `python3 -c 'import gemato; print(gemato.__version__)'` → **20.15**;
source at `/usr/lib/python3.14/site-packages/gemato/cli.py`, read 2026-12-03.
GLEP 74 is the local `docs/glep/glep-0074.rst`.

- **Default input is standard input.** `HashCommand.add_options` gives `paths`
  `nargs='*', default=['-']` (`cli.py:534-537`) and `parse_args` stores
  `args.paths` unchanged (`cli.py:542-546`). `__call__` then treats a `-` path
  as `hash_file(sys.stdin.buffer, …)` (`cli.py:554-559`). Probe:
  `printf abc | gemato hash -H SHA512` → `STDIN - 3 SHA512 ddaf…`, rc 0.
- **`STDIN - <size> <hash>` row shape.** For `p == '-'` it builds a
  `ManifestFileEntry('-', size, …)` and prints
  `' '.join(e.to_list('DATA' if p != '-' else 'STDIN'))` (`cli.py:560-564`).
  `ManifestFileEntry.to_list` returns `[tag, encoded_path, size, name, value…]`
  (`manifest.py:168-172`); the encoded path of `-` is `-`. Probe:
  `printf abc | gemato hash -H SHA512 -` → the same `STDIN - 3 …` line.
- **GLEP 74 does not define an `STDIN` tag.** Its file tags are `DATA`
  (`glep-0074.rst:290-293`), `DIST` (`:295-304`), and the deprecated
  `EBUILD`/`MISC`/`AUX` (`:307-323`). The `STDIN -` row is gemato's CLI
  convention for a stream, not a Manifest entry; we mirror it for parity, and
  keep `DATA` for real paths.
- **`-h` is help.** `main` builds an `argparse.ArgumentParser` and calls
  `add_subparsers()` (`cli.py:708-711`); each command is added with
  `subp.add_parser(cmd.name, help=…)` (`cli.py:723`), so every subparser gets
  argparse's default `-h/--help`. Probe: `gemato hash -h` prints the `hash`
  usage and exits 0. `-H/--hashes` is a separate, `required=True` option
  (`cli.py:538-540`); `gemato hash /dev/null` without `-H` exits 2 with
  "the following arguments are required: -H/--hashes".

## Decisions

1. **`-h`: follow gemato.** It is help and exits 0; the hash list is
   `-H/--hashes` only. The old `-h` hash-name alias was the reported bug
   (plan §S1, gap table row `-h` = **bug**), so it is removed. `--help` keeps
   working and prints the same text.
2. **Default hashes `BLAKE2B SHA512`: keep the documented difference.**
   gemato's `-H` is mandatory (`cli.py:538-540`); sestante's default is
   already recorded in the code note and `docs/gemato.md`, matches the
   `create`/`update` fallback in `gemato/write.rs:157`, and removes no
   capability from a user who names `-H`. It is a convenience difference, not
   a correctness one: every hash that is printed is fully computed, and the
   parity cases (`-H` given) are byte-identical to gemato. This is the
   recorded decision requested by the entry; if the owner prefers strict
   `-H`-required, only the `unwrap_or` and one test change.

## Red

New tests in `crates/sestante/tests/gemato.rs` failed against the old code:

- `hash_defaults_to_standard_input` → rc 2 "hash needs at least one FILE".
- `hash_without_hashes_uses_blake2b_and_sha512` → same rc 2.
- `hash_dash_reads_standard_input` → second line was
  `DATA STDIN 2 SHA256 …` instead of `STDIN - 2 SHA256 …`.
- `hash_dash_h_prints_usage` → rc 2 "gemato: -h needs a value".

Each docstring cites the gemato 20.15 `cli.py` line range above.

## Green

`fn hash` (`crates/sestante/src/applets/gemato/mod.rs`):

- Parses only `H`, `hashes` and `j` as value-taking; `h` is a boolean help
  flag alongside `help`, so `-h` prints `USAGE` and exits 0.
- Defaults the input list to `["-"]` when no positional `FILE` is given.
- Renders `STDIN - <size> <hash> <value>…` for `-` and keeps
  `DATA <escaped path> <size> …` for real files. JSON uses the path `-` for
  standard input (it previously said `STDIN`).
- Reads standard input in process and reports a read error as
  `standard input: …`, as before.

No files are written: `hash` is read-only and only renders rows.

## Stdin seam

`hash` still reads `std::io::stdin`, which `sestante::run_with` cannot feed.
The plan allows either a seam or `Command` with `Stdin::piped`; the existing
convention for exactly this is a child process (`qmanifest`'s
`generate_signs_with_the_passphrase_from_stdin`,
`crates/sestante/tests/qmanifest.rs`). Added `gemato_piped` in
`tests/gemato.rs`: spawns `CARGO_BIN_EXE_sestante gemato …` with piped stdin
and captures stdout/stderr/exit status. Read-only; it writes nothing itself.

## Docs and notes

- `LLM/code-notes/sestante/applets/gemato.md` `## fn hash`: rewritten with the
  `STDIN -` row, the stdin default, `-h` = help, and the kept default-hash
  difference, each with the gemato file:line.
- `docs/gemato.md` line 32 corrected: it said "(STDIN for -)", which was not
  gemato's row shape; it now describes the stdin default and `STDIN -` row.
- Ran `python3 LLM/tools/code_notes_index.py --check` → up to date.

## Verification

- `cargo fmt --check` → clean.
- `cargo clippy --release --all-targets` → 0 warnings.
- `cargo test -p sestante --test gemato` → 26 passed, 0 failed (8 hash tests).
- `cargo test -p sestante` (whole crate) → every target `ok`, 0 failed.
- Probes beside gemato 20.15: stdin default and explicit `-` produce the same
  `STDIN - 3 SHA512 ddaf…` line; `hash -h` prints usage, rc 0.
- Not run (no merge path, no pmtest contract test touches sestante): full
  workspace `cargo test --release`, pmtest suite, L0/L1 beds.

## Inconsistencies noticed

- `docs/gemato.md` line 32 described the old `DATA`-with-`STDIN` shape; fixed.
- The plan's S1 text still calls the default-hash question "owner decides";
  this report records the kept-difference decision and the reason. Plans are
  not edited per the brief.
- `USAGE` already listed `hash [-H HASHES] [FILE...]` with an optional
  `-H`, which matches the kept default; no change needed there.

Status: DONE_WITH_CONCERNS
