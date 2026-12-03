# Backlog 900 — sestante gemato output/help/exit-status parity decision record

Date: 2026-12-03
Branch: `sestante/backlog-882-921` (both repos; no commit made)
Scope: `crates/sestante/src/applets/gemato/mod.rs` (one help flag),
`crates/sestante/tests/gemato.rs` (one test), `docs/gemato.md`,
`LLM/code-notes/sestante/applets/gemato.md`.

## Grounding (gemato 20.15)

- Version: `python3 -c 'import gemato; print(gemato.__version__)'` → **20.15**;
  source `/usr/lib/python3.14/site-packages/gemato/`, read 2026-12-03.
- Probes ran `/usr/bin/gemato` (20.15) and the release `sestante` built from
  this tree (`target/release/sestante`, version 300.83.0) on scratch trees
  under `/tmp/opencode/s900`; `gpg` 2.5.24 with a throwaway
  `GNUPGHOME`.
- All gemato INFO/WARNING/ERROR rows below went to **standard output**
  (its logging handler); its argparse usage errors and Python tracebacks went
  to standard error. sestante writes findings and summaries to standard
  output and refusals to standard error.
- `-R` was passed to the gemato `-K` probes: key refresh and its
  `Refreshing keys...`/`Keys refreshed.` lines are #895's gap, not this record.

## Per-command observations

"gemato" is the reference tool, not the sestante applet.

| Command | gemato 20.15 (stdout unless noted; exit) | sestante (stdout/stderr; exit) |
|---|---|---|
| (no command) | argparse usage then `error: No function specified` on stderr; **2** | shared `USAGE` on stderr; **2** |
| `-h` / `--help` | top-level argparse usage; **0** | shared `USAGE`; **0** |
| `verify TREE` (ok) | `Using top-level Manifest: TREE/Manifest`, `Manifest timestamp: 2026-12-03 12:32:04 UTC`, `Verifying TREE...`, `TREE verified in 0.00 seconds`; **0** | `verified /abs/TREE: 3 files checked`; **0** |
| `verify -K KEY -R TREE` (signed) | the same four rows plus `Valid OpenPGP signature found:` and five `- status/valid/primary key/subkey/timestamp` lines (`cli.py:182-195`, `cli.py:301-302`); **0** | `verified /abs/TREE: 3 files checked`; **0** |
| `verify TREE` (symlinked file mismatches) | `WARNING Path contains symlinks. Real file path: .../b/sub/y` (`cli.py:310-318`), then `ERROR Manifest mismatch for a/x` + `__size__`/hash detail; **1** | `a/x: SHA512 mismatch: file has ...`, `verification of /abs/TREE failed: 2 problems`; **1** |
| `verify -k TREE` (two stray files) | both `ERROR Manifest mismatch for ...` rows, in walk order (`new2` then `new1`), then `verified in 0.01 seconds`; **1** | both findings sorted by path, then the summary; **1** |
| `verify` in a tree with no Manifest | `ERROR Top-level Manifest not found in empty`; **1** | `top-level Manifest not found` + `verification of empty failed: 1 problems`; **1** |
| `verify -q TREE` (ok) | nothing; **0** | nothing; **0** |
| `hash -H SHA512 FILE` | exact `DATA path 6 SHA512 ...` row; **0** | identical row; **0** |
| `hash -H SHA512 MISSING` | Python `FileNotFoundError` traceback on stderr; **1** (uncaught) | `gemato: MISSING: No such file or directory (os error 2)` on stderr; **2** |
| `openpgp-verify -K KEY FILE` (ok) | `Valid OpenPGP signature found in FILE:` + five detail lines (`cli.py:612-614`); **0** | `FILE: good signature by 9DCB...`; **0** |
| `openpgp-verify -h` / `--help` | per-command argparse usage; **0** | **before:** `gemato: -h is not an option of this command` on stderr, **2**. **After the follow-up:** shared `USAGE`, **0** |
| `openpgp-verify-detached -h` | per-command argparse usage; **0** | same as above (fixed) |
| `gpg-wrap -h` | gpg-wrap argparse usage; **0** | `gemato: gpg-wrap is not implemented` on stderr; **2** (kept) |
| `create -p ebuild -H SHA512 -t TREE` | `Creating Manifests in TREE...`, `TREE updated in 0.03 seconds`; **0** | `TREE: 2 Manifests written, 0 unchanged, 2 files hashed, 0 reused`; **0** |
| `create -q ...` | nothing; **0** | nothing; **0** |
| `update -p ebuild -H SHA512 TREE` | `Updating Manifests in TREE...`, `TREE updated in 0.03 seconds`; **0** | one counts line; **0** |
| `update ... TREE/b` (sub-directory) | `Updating Manifests in TREE/b...`, **0**; `b/Manifest.gz` gained the new file and the top Manifest's `MANIFEST` entry was re-hashed; `gemato verify TREE` still returns 0 | `gemato: TREE/b: lies below the top-level Manifest in /abs/TREE; run update there` on stderr; **2** |
| `update deep/metadata/dtd` (three levels, file edited) | `Updating Manifests in deep/metadata/dtd...`, **0**; ancestor `MANIFEST` entries rewritten, `TIMESTAMP` untouched (non-empty `relpath`, `cli.py:460-462`); `gemato verify -k deep` returns 0 | same refusal (the check is path-based); **2** |
| failed write: `update` over a Manifest with an unknown tag | `INFO Updating...` then `ERROR Invalid Manifest line: BOGUS TAG HERE`; **1** (`ManifestSyntaxError`, caught at `cli.py:738-740`) | `gemato: TREE: /abs/TREE/b/Manifest: syntax error: unknown entry type: BOGUS TAG HERE` on stderr; **2** |
| failed write: `create -H MD5 -s` | `ERROR Some of the requested hashes are considered insecure: MD5`; **1** | `gemato: create: MD5 is not a secure hash (needed for a signed Manifest)` on stderr; **2** |
| failed write: `create -s -k MISSINGKEY` | `INFO Creating...` + `ERROR OpenPGP signing failed: ... No secret key`; **1** | `gemato: skey: signing failed: gpg: ... No secret key` on stderr; **2** |
| `create -p default` with no `-H` (already #899) | `ERROR --hashes must be specified if not implied by --profile`; **1** | same text, prefixed `gemato: create: `, on stderr; **2** |

(The sestante rows above are the state of this tree; the only behaviour change
made by this slice is the two OpenPGP `-h` rows.)

## Decisions

1. **Manifest timestamp and signature details on `verify`: keep sestante's
   shorter output (deliberate difference).** gemato's INFO block is
   diagnostic: the timestamp is one Manifest line, the signature verdict is
   already reported when it fails (sestante puts `signature check failed:
   <detail>` in the finding) or by `openpgp-verify`, and the elapsed time is
   not reproducible. Adding them would change pinned output for no new
   information a script or a user cannot get from the Manifest and
   `openpgp-verify`. Recorded in the code note (`## output and exit status`).
2. **Symlink warning (`cli.py:310-318`): keep it out (deliberate).** sestante
   follows links and reports the mismatch at the Manifest path
   (`a/x: SHA512 mismatch`), which names the entry that failed; gemato's extra
   line prints a host-resolved real path, making output machine-dependent.
   `ls -l` answers the same question locally.
3. **`-h`/`--help` on every command: adopt (small follow-up, done).** gemato's
   argparse gives every subparser `-h` (`cli.py:708-724`). `verify`, `hash`
   and `create`/`update` already answered; `openpgp-verify` and
   `openpgp-verify-detached` refused `-h` as unknown. Added `h` to the known
   list and checked help before unknown in `openpgp()` (`mod.rs`), plus
   `openpgp_verify_dash_h_prints_usage` in `tests/gemato.rs`. The output stays
   the shared one-line-per-command `USAGE`, not gemato's per-command argparse
   text: one place to maintain, same information. `gpg-wrap -h` still gets the
   "not implemented" refusal: the whole command is refused until its own slice
   (#894), so claiming to help with a command that cannot run would mislead.
4. **Exit status of a failed write: keep 2 (deliberate, recorded owner
   decision).** gemato catches `GematoException` at `cli.py:738-740` and
   returns 1, the same code as a verification failure; sestante's contract is
   0 ok, 1 a check failed, 2 usage/I-O/no `gpg`/writing command
   (`write.rs:93-96`). A syntax error in an existing Manifest, a bad hash set
   and a signing failure all exit 2 here by that rule. This is `09.875`'s
   "exit contract stays 0/1/2 unless S9 records an owner decision" and the
   record is this item. Relationship to #899: #899 chose 2 for the missing
   `-H` refusal (gemato 1); this keeps that and every other failed write on
   the same rule. If the owner prefers gemato's single 1, the change is
   confined to the `create::run` error arm in `write.rs` plus the tests that
   pin 2 (usage errors would stay 2, as gemato's argparse does), and this
   paragraph is the reason it was not done.
5. **Sub-directory `update`: keep the refusal, with a corrected rationale
   (deliberate difference; follow-up candidate).** The plan and the old code
   note said gemato "leaves its parents stale". The probe says otherwise:
   `gemato update deep/metadata/dtd` after editing `metadata/dtd/x` rewrote the
   ancestor `MANIFEST` entries and skipped the `TIMESTAMP` refresh
   (`cli.py:460-462`), and `gemato verify -k deep` still returned 0; the
   two-level `update subg/b` case also left `subg` verifying. gemato refreshes
   only the named subtree, not the rest of the tree — a real capability, not
   corruption. sestante still refuses (`write.rs:81-91`) because its writer
   plans one tree from the named root and a sub-tree plan would have to keep
   the ancestors' `MANIFEST` entries, compression and signature decisions
   coherent. That is a feature slice of its own, not an audit fix; the cost of
   the refusal is that a one-category refresh runs `update` at the root, so the
   tree is never half-refreshed. Recorded as a follow-up candidate for the
   owner; no code change here.
   *(Correction for the plan `09.875` §Review focus and the old note text,
   which called the parent entries stale.)*

## Files changed

- `crates/sestante/src/applets/gemato/mod.rs` — `h` added to the OpenPGP
  commands' known options; the help check (`["h", "help"]`) moved before the
  unknown-option check, matching `verify`, `hash` and `create`/`update`.
- `crates/sestante/tests/gemato.rs` — new
  `openpgp_verify_dash_h_prints_usage`, covering `-h` and `--help` on both
  commands with the gemato citation in the docstring.
- `LLM/code-notes/sestante/applets/gemato.md` — new `## fn run (write.rs)`
  (sub-directory refusal, gemato's subtree-only refresh) and
  `## output and exit status (gemato 20.15)` (the per-command decision
  record).
- `docs/gemato.md` — short "Sestante's output and exit status" section
  pointing at the note for the full table.

No product behaviour other than the help flag changed. No commit made; the
tree carries the other uncommitted slices of this branch.

## Commands run (verification)

- `cargo fmt --check` → clean.
- `cargo clippy --release --all-targets -- -D warnings` → finished, 0 warnings
  (`/tmp/opencode/s900-clippy.log`).
- `cargo build --release` → finished (`/tmp/opencode/s900-build2.log`).
- `cargo test --release -p sestante --test gemato` → 37 passed, 0 failed
  (36 before the new test).
- `python3 LLM/tools/code_notes_index.py --check` → up to date.
- `python3 LLM/tools/check_links.py` → 0 broken links.
- `cargo test --release -p sestante` → 48 targets, 691 tests passed, 0 failed
  (including `gemato` 37/37), doc-tests 0; run through the named scope
  `s900-test` (`/tmp/opencode/s900-test.log`).
- Not run: full workspace tests, the pmtest contract suite (no gemato contract
  test exists), the L0/L1 beds. No merge path changed; only scratch trees
  under `/tmp/opencode/s900` were written and they were removed.

## Owner questions

1. **Exit 2 for a failed write.** Recorded as kept (decision 4). gemato uses 1
   for both a failed check and a failed write; sestante keeps them apart. If
   the owner wants gemato's single 1, the change is the `create::run` error arm
   in `write.rs` plus the tests that pin 2.
2. **Sub-directory `update`.** gemato 20.15 supports it safely (ancestor
   `MANIFEST` entries rewritten, `TIMESTAMP` untouched, tree still verifies);
   sestante refuses. The refusal is kept as a deliberate difference because a
   subtree plan is a feature slice, not an audit fix. Confirm, or file the
   capability as its own numbered slice.
3. **Plan text.** `09.875-sestante-gemato.opus.md` §Review focus still says a
   sub-directory update "leaves its parents stale"; the probe contradicts it.
   Corrected in the code note and this report; the plan was not edited here.

Status: DONE_WITH_CONCERNS
