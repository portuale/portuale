# Backlog 898 — sestante gemato `create`/`update -C`: bz2, xz, lzma

Date: 2026-12-03
Branch: `sestante/backlog-882-921` (both repos; no commit made, nothing pushed)
Scope: `crates/sestante/src/applets/gemato/{create,write,mod}.rs`,
`crates/sestante/src/applets/qmanifest.rs`,
`crates/sestante/tests/gemato.rs`, `docs/gemato.md`,
`LLM/code-notes/sestante/applets/gemato.md`.
No backlog file and no plan was edited.

## Grounding (gemato 20.15)

Version: `python3 -c 'import gemato; print(gemato.__version__)'` → **20.15**;
source at `/usr/lib/python3.14/site-packages/gemato/`, read 2026-12-03.

- **The option.** `create`/`update` get `-C/--compress-format` from
  `BaseUpdateMixin.add_options` (`cli.py:337-339`), a free string stored as
  `init_kwargs['compress_format']` (`cli.py:381-382`). It is not validated
  there, and the subparser accepts any value.
- **The formats implemented by gemato.** `compression.py:34-43` opens `gz`
  (gzip), `bz2` (`bz2.BZ2File`), `xz` (`lzma.FORMAT_XZ`) and `lzma`
  (`lzma.FORMAT_ALONE`); anything else raises `UnsupportedCompression`
  (`compression.py:43`, class at `exceptions.py:12`). The four suffixes are
  `get_potential_compressed_names` (`compression.py:109-127`).
- **Per-profile defaults.** `set_loader_options` fills
  `compress_watermark = 128` and `compress_format = 'gz'` when the profile
  leaves them unset (`profile.py:127-135`), for every profile including
  `ebuild`.
- **The Manifest name follows the format.** When a Manifest is saved and the
  watermark says it should be compressed while it currently is not,
  `save_manifests` computes `new_mpath = mpath + '.' + compress_format`
  (`recursiveloader.py:826-840`), saves that name through
  `open_potentially_compressed_path` (`recursiveloader.py:380-411`) and unlinks
  the old path. The top-level Manifest file name is tracked and updated on
  such a rename (`recursiveloader.py:841`).
- **The top Manifest is never compressed.** `DefaultProfile.want_compressed_manifest`
  returns `unc_size >= compress_watermark and relpath != 'Manifest'`
  (`profile.py:64-72`); the `x`-less earlier comment states the same.
- **An old-ebuild package Manifest is never compressed.**
  `BackwardsCompatEbuildRepositoryProfile.want_compressed_manifest` returns
  `False` when the Manifest has an `EBUILD` entry (`profile.py:157-170`).
- **Unknown `-C` fails lazily, exit 1.** An unsupported name only raises when
  a Manifest is actually compressed, `GematoException` is caught at
  `cli.py:725-738` and the command returns 1. Live probe:
  `gemato create -p ebuild -C zip DIR` on an already-current tree returns 0
  because nothing is saved; on a Manifest that needs compressing it errors and
  exits 1. Sestante's earlier refusal with exit 2 is therefore a deliberate
  difference (recorded in the note).

### Live probes (gemato 20.15 vs the built sestante, 2026-12-03)

Scratch tree in `/var/tmp`: one repo tree with
`app/foo/{foo-1.ebuild,metadata.xml}`, `create -p ebuild -C FMT` with the
sestante binary, then the host tools on the result.

| Probe | sestante after this change | gemato 20.15 |
|---|---|---|
| `create -C gz` | `Manifest`, `app/Manifest.gz`, `app/foo/Manifest.gz` | same names |
| `create -C bz2` | `Manifest`, `Manifest.bz2` nested | same names |
| `create -C xz` | `Manifest`, `Manifest.xz` nested | same names |
| `create -C lzma` | `Manifest`, `Manifest.lzma` nested | same names |
| `gemato verify -k` on each of the four trees | rc 0 | rc 0 |
| `sestante gemato verify -k` on each | rc 0 | — |
| `qmanifest -d -q` on each | rc 0 | — |
| `create` gz, edit a package file, `update -C xz` | old `.gz` unlinked, whole tree `.xz`, `gemato verify` rc 0 | keeps `.gz` |

The last row is the documented difference: gemato's `-C` only names a Manifest
that is compressed for the first time (`recursiveloader.py:826-838` compares
the existing suffix with the watermark decision, not with `-C`), while
sestante applies `-C` to every Manifest it writes. The backlog entry asks for
the name to change with the format and the old file to be removed, so the
conversion is the intended contract here.

## Red

Three new tests in `crates/sestante/tests/gemato.rs` run against the
pre-change binary:

- `create_round_trips_every_compression_format` → exit 2,
  `gemato: create: compression format bz2 is not supported (gz only)`.
- `update_round_trips_every_compression_format` → exit 2 for the same reason.
- `update_switches_manifest_compression_and_removes_the_old_name` → exit 2,
  `compression format xz is not supported (gz only)`.

`bad_calls_are_refused_and_write_nothing` had pinned `-C xz` as the refused
case; it now pins `-C zip` (an unknown format stays exit 2).

## Green

### `create.rs`

- New `Compression { Gz, Bz2, Xz, Lzma }` with `parse` (the four suffixes plus
  `gzip`/`bzip2` aliases, anything else an error), `suffix` and `encode`.
- `encode`: gzip stays in process (`crate::gzip::encode`, flate2); `bz2`,
  `xz` and `lzma` go through `bzip2 -c`, `xz -c` and `xz --format=lzma -c`
  via the existing `sig::run` (argv-built `Command`, stdin pipe, captured
  stdout). A missing tool or non-zero exit is a write error.
- `Config` gains `format: Compression`. `finish` decides compression exactly
  as before (`!top && !old_style && size >= watermark`) and now names the file
  `Manifest<suffix>` and encodes with the configured format. The old
  `Manifest*` removal list already covers a name change.

### `write.rs`

- `-C` is parsed once into `Compression`; the default is `Gz` (gemato
  `profile.py:130-135`). No second validation pass, so an unknown format is
  still exit 2 with the full list in the message.

### `qmanifest.rs`

- `-g` keeps its gzip output (`format: create::Compression::Gz`); its writer
  is the same `create::run`, so the new field had to be supplied.

### `mod.rs`

- `USAGE` now shows `[-C FORMAT]` on the `create|update` line (it showed
  `-c` but not `-C`).

### Tests

- `create_round_trips_every_compression_format`: per format, create, no stale
  other `Manifest*`, top stays plain, `sestante verify` rc 0, `qmanifest -d`
  rc 0. Docstring cites `cli.py:337-339`, `compression.py:34-43`,
  `compression.py:109-115`, `profile.py:69-72`.
- `update_round_trips_every_compression_format`: per format, create then
  update after an edit, same suffix kept, verify and `qmanifest -d` rc 0.
- `update_switches_manifest_compression_and_removes_the_old_name`: gz → xz
  update, `.xz` written, `.gz` gone, top plain, verify and `qmanifest -d`
  rc 0.
- `old_ebuild_keeps_package_manifests_plain_for_every_format`: bz2/xz/lzma
  with `-p old-ebuild` still writes a plain package `Manifest`, compresses the
  non-package ones, verifies and passes `qmanifest -d`. Docstring cites
  `profile.py:157-170` and `profile.py:69-72`.
- `create_is_deterministic_and_atomic` additionally creates twice with bz2,
  xz and lzma and compares the nested Manifest bytes, so the no-timestamp
  claim is pinned for the child-process encoders too.
- `bad_calls_are_refused_and_write_nothing` now uses `-C zip`.

### Docs and code note

- `docs/gemato.md`: `-C FORMAT` names the four formats, default `gz`.
- `LLM/code-notes/sestante/applets/gemato.md`: `create::run` bullet updated
  and a new `## enum Compression (create.rs)` with the gemato citations, the
  lazy-failure difference, the conversion difference and the step-8 review.
  `python3 LLM/tools/code_notes_index.py --check` → up to date.

## Step-8 child-process review (`bzip2`/`xz`)

The new children are `Command::new(program).args(args)` — argv, never a shell
command string; no path arguments, the Manifest text is written to the stdin
pipe that `sig::run` already creates, and the tool writes the compressed bytes
to stdout, which is captured whole in memory. There is no temporary file, no
environment variable is set, and the process reads and writes nothing on the
filesystem. Output then follows the existing `manifest_write::write_atomic`
temp-file-in-the-same-directory plus rename, so the write surface is unchanged.
A missing binary surfaces as `cannot run bzip2: …` / `cannot run xz: …` and
aborts the plan before any Manifest is written (the tree is planned in memory
first). Determinism: bzip2, xz and lzma store no mtime, verified by creating
twice and comparing bytes. Not the merge path: no VDB lock, no glibc+bash
gate.

## Verification

- `cargo fmt --check` → clean.
- `cargo clippy --release --all-targets` → 0 warnings.
- `cargo test --release -p sestante` → every target ok, 0 failed
  (`tests/gemato.rs`: 33 passed, was 29; `tests/qmanifest.rs`: 16 passed).
- Live probes above against gemato 20.15 (four formats verify with both
  implementations and with `qmanifest -d`; format switch verified).
- Not run: workspace `cargo test --release` beyond the `sestante` crate, the
  pmtest suite, and L0/L1 beds. This slice changes no portuale code and adds
  no fixture; pmtest has no sestante contract test for these applets.
- `/var/tmp/sestante-898-probe*` scratch trees removed.

## Inconsistencies noticed

- The brief/backlog says gemato "accepts any format `compression.py` maps";
  in gemato 20.15 `-C` is an unvalidated free string and an unknown name fails
  only when a Manifest is actually saved (exit 1). Sestante keeps its earlier,
  stricter parse-time refusal (exit 2), as planned.
- gemato's `-C` does not convert an already-compressed Manifest (the suffix
  only follows the watermark decision); sestante converts every Manifest it
  writes. Documented as a deliberate difference.
- `USAGE` in `gemato/mod.rs` listed `-c` but not the implemented `-C`; fixed
  here.

Status: DONE
