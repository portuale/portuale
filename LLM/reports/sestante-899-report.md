# Backlog 899 — sestante gemato `create`/`update`: `-p default` needs `-H`, `-j` validation

Date: 2026-12-03
Branch: `sestante/backlog-882-921` (both repos; no commit made)
Scope: `crates/sestante/src/applets/gemato/{create,write,mod}.rs`,
`crates/sestante/tests/gemato.rs`, `docs/gemato.md`,
`LLM/code-notes/sestante/applets/gemato.md`.

## Grounding (gemato 20.15)

Version: `python3 -c 'import gemato; print(gemato.__version__)'` → **20.15**;
source at `/usr/lib/python3.14/site-packages/gemato/`, read 2026-12-03.
Probes ran the installed `/usr/bin/gemato` (same 20.15) on a scratch tree.

### `-p` / `-H` implication table

| profile | implies hashes? | source |
|---|---|---|
| `default` | **no** (`DefaultProfile.set_loader_options` is a no-op) | `profile.py:8-23` |
| `ebuild` | yes, `['BLAKE2B', 'SHA512']` when `loader.hashes is None` | `profile.py:124-127` |
| `old-ebuild` | yes, inherits `EbuildRepositoryProfile` unchanged | `profile.py:138-156` |

`create` builds the loader and then refuses a null hash set
(`cli.py:499-508`); `update` does the same after finding the top Manifest
(`cli.py:418-431`). The message is exactly:

```
ERROR    --hashes must be specified if not implied by --profile
```

and the command returns **1** (a runtime `LOGGER.error` + `return 1`, not an
argparse usage error). Probe: `gemato create -p default tree` → the line above,
rc 1; the same for `gemato create tree` (no `-p`, no `-H`). `gemato create
-p ebuild tree` and `-p old-ebuild tree` succeed with `BLAKE2B` + `SHA512`; a
`-H` list is accepted with any profile.

The backlog entry cites `cli.py:498-501`; in the installed 20.15 tree the
`create` refusal is `cli.py:504-508` (498-501 is the `for p in self.paths:`
prologue). The plan §S8 cites `cli.py:427-431`, which is the `update` copy.
Both are recorded above.

### `-j` validation

`-j/--jobs` is declared `type=int` (`cli.py:206-209`); `parse_args` rejects
values below 1 with `argp.error('--jobs must be positive')`
(`cli.py:229-232`). Both cases are argparse usage errors (exit **2**):

```
$ gemato create -j 0 -p ebuild tree
usage: ... [-h] ... {verify,update,create,...} ...
...: error: --jobs must be positive
rc=2

$ gemato create -j abc -p ebuild tree
...: error: argument -j/--jobs: invalid int value: 'abc'
rc=2

$ gemato create -j 4 -p ebuild tree
INFO     Creating Manifests in tree...
rc=0
```

`-j -1` parses as the integer -1 and takes the same `--jobs must be positive`
path. The value is never used beyond validation: gemato 20.x removed parallel
work (the `docs/gemato.md` note says why), so a positive value is accepted and
the run stays serial.

## Decisions

- **Missing hashes is refused in the shared config.** Without `-H`, the
  profile supplies the list through `Profile::implied_hashes`; `default`
  supplies none, so the call fails with gemato's exact wording. Both `create`
  and `update` go through `write.rs::config`; `qmanifest -g` builds its
  `Config` directly with `layout.conf`'s hashes and is unaffected.
- **Exit status 2, not gemato's 1.** Plan §S8 says `create -p default` → exit 2,
  and the existing `create` with no arguments test already pins 2. gemato's 1
  is an artifact of checking after loader construction; sestante treats a
  missing option as the usage error it is. The message text matches; the exit
  difference is documented in the code note and below.
- **`-j` messages mirror argparse.** Non-positive → `--jobs must be positive`;
  non-integer → `argument -j/--jobs: invalid int value: '<v>'`; both with the
  usual `gemato: <command>: ` prefix and exit 2.
- `USAGE` and `docs/gemato.md` now show `-j N` and the `-H` rule for `default`.

## Red

New tests in `crates/sestante/tests/gemato.rs`, each docstring citing the
gemato 20.15 lines above:

- `create_and_update_require_hashes_when_the_profile_implies_none` — against
  the old code `create -p default` returned 0 and wrote a Manifest (observed
  `1 Manifests written, 0 unchanged, 9 files hashed`), and `update -p default`
  returned 0.
- `jobs_must_be_a_positive_integer` — against the old code `-j 0` returned 0
  and wrote `8 Manifests`; the non-integer and negative cases were accepted
  too.
- `ebuild_profiles_imply_blake2b_and_sha512` — passed before and after; it
  pins the positive half of the implication table so the refusal cannot later
  swallow the ebuild profiles.

## Green

- `create.rs`: `Profile::implied_hashes()` returns `None` for `default` and
  `Some("BLAKE2B SHA512")` for `ebuild`/`old-ebuild`.
- `write.rs::config`: parses `-p` once (defaulting to `default`), validates
  `-j` before hash resolution, then takes `-H` when present or the profile's
  implied list, otherwise `--hashes must be specified if not implied by
  --profile`. The old "a profile or a list of hashes is needed" branch is
  subsumed by the new rule.
- `mod.rs`: `USAGE` gained `[-j N]` (and the missing `-C FORMAT`, unrelated
  text visible in the same line).

## Verification

- `cargo fmt --check` → clean.
- `cargo clippy --release --all-targets` → 0 warnings
  (`/tmp/opencode/s899-clippy.log`).
- `cargo test -p sestante --test gemato` → 36 passed, 0 failed.
- `python3 LLM/tools/code_notes_index.py --check` → up to date.
- `cargo test --release -p sestante` → 48 targets, 690 tests passed, 0 failed
  (including `gemato` 36/36 and `qmanifest`), doc-tests 0; run through the
  named scope `s899-test` (`/tmp/opencode/s899-test.log`).
- Not run: full workspace `cargo test --release`, the pmtest contract suite,
  the L0/L1 beds. No merge path changed, no contract test exercises
  `gemato`/`qmanifest -g`, and the scratch trees are the only writes.

## OWNER QUESTION

1. **#892's kept `gemato hash` default.** No contradiction: `hash` still
   defaults to `BLAKE2B SHA512`, and that decision stands unchanged. However,
   the #892 report and code note justified the default partly by "matches the
   `create`/`update` fallback in `write.rs:157`". This slice removes that
   fallback for the `default` profile only (the ebuild profiles still imply the
   same set, as gemato does). If the owner intended one shared fallback across
   every writing command, that intent is now not met; otherwise the `hash`
   default rests on its own "removes no capability" reason.
2. **Exit status for missing hashes.** gemato returns 1; this slice follows
   plan §S8 and sestante's usage-error convention with 2. If exact gemato
   parity is preferred, change the refusal to exit 1 and update
   `bad_calls_are_refused_and_write_nothing`'s no-argument assertion.

Status: DONE_WITH_CONCERNS
