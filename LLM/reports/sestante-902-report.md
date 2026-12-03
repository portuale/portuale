# sestante backlog 902 — gemato Manifest parser: `DIST` with a directory path

Date: 2026-12-03
Branch: `sestante/backlog-882-921` (portuale worktree; no commits, no branch
switch, no push)
Scope: read-only parse change plus tests. Backlog files and plans not edited.

## Grounding (gemato 20.15, GLEP 74)

Reference implementation: gemato 20.15, `/usr/lib/python3.14/site-packages/gemato`.
Host CLI: `/usr/bin/gemato` (python-exec wrapper).

- `manifest.py:218-236` — `ManifestEntryDIST.from_list` calls
  `process_path(data[:2])` and then, before reading the checksums:

  ```python
  if '/' in path:
      raise ManifestSyntaxError(
          f'{data[0]} line: file name expected, got directory '
          f'path: {path}')
  ```

  so the rejection is a `ManifestSyntaxError` with the message
  `DIST line: file name expected, got directory path: a/b`. The check is
  on the **decoded** path (`process_path` applies the `\xNN`/`\uNNNN`/
  `\UNNNNNNNN` escapes first).
- `cli.py:736-740` — `main()` catches `GematoException` (the base class of
  `ManifestSyntaxError`, `exceptions.py:34-37`), logs it at ERROR and
  `return 1`.
- `manifest.py:137-166` — `ManifestFileEntry.process_checksums` requires at
  least path+size but imposes **no** minimum on the checksum pairs, so zero
  checksums is accepted; `verify.py:208-231` then verifies only the size
  (`__size__`).
- GLEP 74 (`docs/glep/glep-0074.rst:295-300`) defines
  `DIST <filename> <size> <checksums>...` ("The filename must match the
  filename used to store the fetched file"), i.e. a file name, not a path.
  GLEP 74 `:195-199` says file entries list "one or more checksums", which
  gemato 20.15 does not enforce.

Probe (2026-12-03, gemato 20.15, a scratch tree under `/var/tmp`):

```
$ printf x > a
$ printf 'DIST a/b 1 SHA512 <sha512(x)>\nDATA a 1 SHA512 <sha512(x)>\n' > Manifest
$ gemato verify -P .
ERROR    DIST line: file name expected, got directory path: a/b
rc=1

$ printf 'DATA a 1\n' > Manifest
$ gemato verify -P .
INFO     Using top-level Manifest: ./Manifest
INFO     Verifying ....
INFO     . verified in 0.00 seconds
rc=0

$ printf 'DATA a 2\n' > Manifest
$ gemato verify -P .
WARNING  Path contains symlinks. Real file path: /var/tmp/gmprobe.XXXXXX/a
ERROR    Manifest mismatch for a
           __size__: expected: 2, have: 1
rc=1
```

## Decision on the zero-checksum question

Keep accepting an entry with no checksum and verify it by size alone, matching
gemato 20.15. GLEP 74's "one or more checksums" is not enforced by the
reference implementation, and rejecting a Manifest that gemato accepts would
make sestante stricter than the format's own reference tool for no user
benefit. The decision is recorded in `docs/gemato.md` (Manifest file format)
and in the code note (`LLM/code-notes/sestante/applets/gemato.md`,
`## fn parse (manifest.rs)`), which previously listed it as an open question.

## Change

`crates/sestante/src/applets/gemato/manifest.rs`, `parse_line` — after
unescaping (`safe_path`) and the `AUX` prefix step:

```rust
// GLEP 74 "Modern Manifest tags": a DIST entry names a distfile, not a
// path; gemato rejects a directory path here.
if tag == "DIST" && path.contains('/') {
    return Err("DIST takes a file name, not a directory path".into());
}
```

The check sits on the one shared parser path, so it covers the top Manifest,
nested Manifests, `create`/`update` reading an existing Manifest, and
`qmanifest`; the entry is no longer silently dropped. A malformed Manifest is
reported as `Manifest: syntax error: DIST takes a file name, not a directory
path: <line>` with exit 1 (the existing syntax-error reporting path in
`verify.rs`, `Tree::load` and `report`). The escape-then-check order matches
gemato: `DIST a\x2fb` is rejected too.

### Tests

`crates/sestante/src/applets/gemato/manifest.rs` (unit):

- `syntax_errors` — adds `DIST a/b 1 SHA512 ab` and the escaped
  `DIST a\x2fb 1 SHA512 ab`.
- `dist_must_name_a_file` — pins the exact message and that a plain
  `foo-1.tar.xz` is still `Kind::Dist`.
- `a_file_entry_may_have_no_checksum` — pins zero-checksum acceptance at the
  parser level.

`crates/sestante/tests/gemato.rs` (black-box CLI, docstrings cite gemato
20.15 `manifest.py`/`cli.py` and GLEP 74 `file:line`):

- `a_dist_line_with_a_directory_path_is_a_syntax_error` — the full first
  output line and `failed: 1 problems`, exit 1.
- `a_file_entry_without_a_checksum_is_verified_by_size_alone` — `DATA a 1`
  verifies (exit 0, `1 files checked`); growing the file to 2 bytes fails with
  `a: size mismatch: file has 2, Manifest says 1` (exit 1), matching the
  probed gemato behaviour.

### Docs and notes

- `docs/gemato.md`: `DIST` bullet now says the name is a plain file name and
  a `/` is a syntax error; the checksum bullet records the zero-checksum
  acceptance and size-only check.
- `LLM/code-notes/sestante/applets/gemato.md`, `## fn parse (manifest.rs)`:
  the zero-checksum open question is resolved (accept, matching gemato) and
  the `DIST` bullet records the rejection, message and exit code. No new
  notes file, so no index regeneration; `code_notes_index.py --check` passes.

## Verification

- Red before the parser change (check disabled, same test):
  `assert_eq!(rc, 1)` → `left: 0, right: 1`,
  `a_dist_line_with_a_directory_path_is_a_syntax_error` FAILED. Restored and
  re-ran: passes.
- `cargo test -p sestante --lib applets::gemato::manifest` — 5 passed.
- `cargo test -p sestante --test gemato` — 39 passed.
- `cargo test -p sestante --test qmanifest` — 16 passed (shared parser/reader).
- `cargo fmt --check` — clean.
- `cargo clippy --release --all-targets` — finished, zero warnings
  (`/var/tmp/s902-clippy.log` had only the two summary lines; removed).
- Scratch files under `/var/tmp` created by the probes removed.

Not run: full workspace `cargo test --release` and the pmtest suite — outside
this slice's stated gate (read-only parse change plus tests). No merge-path
change, so the glibc/bash gate does not apply.

## Files touched

The worktree already carried uncommitted changes from other slices; these
edits build on top and nothing was reverted.

- `crates/sestante/src/applets/gemato/manifest.rs`
- `crates/sestante/tests/gemato.rs`
- `docs/gemato.md`
- `LLM/code-notes/sestante/applets/gemato.md`
- `LLM/reports/sestante-902-report.md` (this file)

Status: DONE
