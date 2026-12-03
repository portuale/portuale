# Backlog 893 — sestante `gemato openpgp-verify`/`-detached`: `--no-require-all-good` and stdin data

Date: 2026-12-03
Branch: `sestante/backlog-882-921` (both repos; no commit made, nothing pushed)
Scope: `crates/sestante/src/applets/gemato/{mod,sig,verify}.rs`,
`crates/sestante/tests/gemato.rs`, `docs/gemato.md`,
`LLM/code-notes/sestante/applets/gemato.md` (and its generated `INDEX.md`).
No backlog file and no plan was edited.

## Grounding (gemato 20.15)

Version: `python3 -c 'import gemato; print(gemato.__version__)'` → **20.15**;
source at `/usr/lib/python3.14/site-packages/gemato/`, read 2026-12-03.

- **`--no-require-all-good` on `openpgp-verify`.**
  `OpenPGPVerifyCommand.add_options` adds it with
  `dest="require_all_good", action="store_false", default=True`
  (`cli.py:575-580`), and `parse_args` stores the flag and passes it to
  `verify_file(..., require_all_good=self.require_all_good)`
  (`cli.py:590`, `cli.py:606`). Without the option the default stays `True`.
- **The same option on `openpgp-verify-detached`.** `cli.py:629-634`
  (same `store_false`/default), stored at `cli.py:649`, passed to
  `verify_detached(..., require_all_good=...)` at `cli.py:657`.
- **What the flag changes.** `_process_gpg_verify_output`
  (`openpgp.py:323-453`) first fails on any `BADSIG` *regardless of the
  flag* (`openpgp.py:400-404`). Only afterwards, when
  `not require_all_good`, one signature with status `GOOD`, `valid_sig`
  and `trusted_sig` is enough (`openpgp.py:422-425`); without the flag every
  signature is checked and every good-but-expired, unknown or untrusted
  signature fails (`openpgp.py:427-451`).
- **Detached `DATA -`.** `data_file` is `argparse.FileType("rb")`
  (`cli.py:639-642`), so `-` opens standard input (argparse's
  `sys.stdin.buffer`). `verify_detached` always runs `gpg --verify SIG -`
  and passes that file as `stdin_file` (`openpgp.py:487-512`). The signature
  path is a plain `Path` (`cli.py:635-638`), so `-` there is a literal file
  name, not stdin.

### Live probes (gemato 20.15 vs the built sestante, 2026-12-03)

Scratch `GNUPGHOME` with two ed25519 signing keys; `a.asc` holds only the
first public key; a clear-signed file carries one signature from each key,
and a detached signature over `EAPI=8\n` was made by the first key.

| Probe | gemato 20.15 | sestante after this change |
|---|---|---|
| `openpgp-verify -R -K a.asc clear.asc` (a good + b unknown) | rc 1, "No public key" | rc 1, `unknown public key` |
| same plus `--no-require-all-good` | rc 0, GOOD + NO_PUBLIC_KEY | rc 0 |
| `--no-require-all-good` on a text changed after signing | rc 1, BAD signature | rc 1, `bad signature` |
| `printf 'EAPI=8\n' \| openpgp-verify-detached -K a.asc a.sig -` | rc 0 | rc 0 |
| `printf 'EAPI=9\n' \| … -detached … a.sig -` | rc 1, BAD signature | rc 1, `bad signature` |

The plan §1 probe rows (`printf x | gemato openpgp-verify
--no-require-all-good` accepted; `sestante … -detached SIG -` "bad
signature") match.

**Note on the task/plan wording.** Plan §S2 says "multi-signature input with
one bad signature passes with the flag". That is not gemato 20.15's rule:
`BADSIG` fails even with `--no-require-all-good` (`openpgp.py:400-404`). The
implemented and tested rule is the real one: one good signature wins over
unknown/untrusted/expired ones, never over a bad one. The tests pin that
distinction.

## Red

New tests in `crates/sestante/tests/gemato.rs` were first exercised against
the pre-change `target/release/sestante`, built at 11:40:11 while the first
source edit landed at 11:51:20:

- `openpgp-verify --no-require-all-good …` → exit 2,
  `gemato: --no-require-all-good is not an option of this command`.
- `printf 'hello data\n' | … openpgp-verify-detached -K a.asc a.sig -` →
  exit 1, `-: bad signature by 4BE4D85FF38025C1` (the empty stdin the old
  code passed to `gpg`).

Both match the plan §1 probes. After the change the same probes return the
gemato results in the table above.

## Green

### `sig.rs`

- New `CheckArgs<'a> { args, stdin, require_all_good }` (project rule for a
  multi-argument function); `Env::check(CheckArgs)` replaces the old
  `check(&[&str], &[u8])`.
- `verdict_good` keeps the strict `all(is_good)` when `require_all_good`,
  and otherwise accepts one good signature unless any `BADSIG` is present
  (`!any(is_bad) && any(is_good)`), mirroring `openpgp.py:400-404`,
  `:422-425`. `describe`/`parse_status` are untouched, so the detail string
  still names every reported signature.
- Unit test `one_good_signature_wins_unless_all_are_required` covers good,
  good+unknown, good+bad and unknown-only.

### `mod.rs`

- `openpgp` accepts `--no-require-all-good` on both commands (a boolean; it
  is in `known`, not in the value-taking list), computes
  `require_all_good = !has(...)`, and passes it through `CheckArgs`.
- Detached verification reads `DATA` from standard input when it is `-`
  (whole stream, like `hash`) and feeds those bytes to `gpg --verify SIG -`;
  a real path is still handed to `gpg` to read itself. A read error is
  `-: …`, exit 2.
- `USAGE` lists the option on both command lines.
- `verify.rs` (full-tree check) passes `require_all_good: true`, so tree
  verification is unchanged.

### Tests (`crates/sestante/tests/gemato.rs`)

- `two_signing_keys`: two ed25519 keys in a scratch `GNUPGHOME`, public
  halves exported to `a.asc`/`b.asc`; every test wraps the home in
  `support::GpgAgent`, so the agent is killed on drop and the scratch dirs
  are under the test target directory only.
- `openpgp_verify_accepts_one_good_signature_without_all_good`: file
  clear-signed by both keys, checked with only one public key. Fails
  without the flag, passes with it, and a text edited after signing still
  fails with the flag. Docstring cites `cli.py:575-580`, `:606`,
  `openpgp.py:400-404`, `:422-425`.
- `openpgp_verify_detached_accepts_one_good_signature_without_all_good`:
  two concatenated detached signatures over one file, one key known; same
  two-way assertion. Docstring cites `cli.py:629-634`, `:649`,
  `openpgp.py:500-512`.
- `openpgp_verify_detached_reads_data_from_standard_input`: `SIG -` through
  the existing `gemato_piped` child-process seam, with the correct bytes
  (rc 0) and different bytes (rc 1). Docstring cites `cli.py:639-642`,
  `openpgp.py:506-511`.

### Docs and code note

- `docs/gemato.md`: both command rows show the option and
  `DATA` = `-`; the OpenPGP options paragraph states what the flag accepts
  and that a bad signature still fails.
- `LLM/code-notes/sestante/applets/gemato.md`: new `## fn openpgp (mod.rs)`
  and `## fn Env::check (sig.rs)`, with the gemato `file:line` citations,
  the read-only/write-site review, and the unchanged constructor under
  `## fn Env::new (sig.rs)`. `python3 LLM/tools/code_notes_index.py
  --check` → up to date.

## Step-8 child-process review

Read-only for the user's keyring: no key import outside the temporary
`GNUPGHOME` that `-K` already built (mode 0700, imported keys plus
ownertrust, `gpgconf --kill gpg-agent` and `remove_dir_all` on `Drop`); no
network; no shell (argv-built `Command`, not a command string). The only
new data path is the standard-input bytes for detached `DATA -`, which go
through the same `run` stdin pipe used before; standard input is read whole
into memory, as `hash` already does. No live-system writes; test scratch
data lives under the cargo target tmp directory. Not the merge path, so no
VDB lock and no glibc+bash gate.

## Verification

- `cargo fmt --check` → clean.
- `cargo clippy --release --all-targets` → 0 warnings (one
  `collapsible_if` fixed into a let-chain).
- `cargo test -p sestante --release` → every test target `ok`, 0 failed;
  `tests/gemato.rs` 29 passed (was 26), including the three new tests.
- Live parity probes above against gemato 20.15 (both flag states on both
  commands, detached stdin valid and wrong bytes).
- Not run: workspace `cargo test --release` beyond the `sestante` crate,
  the pmtest suite, and L0/L1 beds. This slice has no portuale code, no
  merge-path change, and pmtest has no sestante contract test (same scope as
  #892).
- Scratch `/var/tmp/gm893-*` probe homes removed and their `gpg-agent`s
  killed; the marker files in `/tmp` were removed too.

## Inconsistencies noticed

- Plan §S2's "one bad signature passes with the flag" contradicts gemato
  20.15 `openpgp.py:400-404`; the code and tests follow the source. Plans
  were not edited, per the brief.
- `## fn Env::new (sig.rs)` in the code note described the whole `check`
  rule though the symbol only builds the keyring; the rule now sits under
  `## fn Env::check (sig.rs)` and the constructor entry is narrower.

Status: DONE
