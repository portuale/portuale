# Backlog 901 — `docs/gemato.md`: nested-Manifest signature sentence

Date: 2026-12-03
Branch: `sestante/backlog-882-921` (both repos)
Scope: documentation only (`portuale/docs/gemato.md`). No product code, no tests,
no fixtures, no backlog or plan edits.

## The stale claim

`docs/gemato.md`, "The Manifest file format", bullet **Signed form** ended with:

> Only the top-level Manifest is signed; nested ones never are.

That contradicts both the specification and the implementation.

## Grounding

- GLEP 74, `docs/glep/glep-0074.rst:120-122` — "The sub-Manifest can also be
  signed using OpenPGP armored cleartext format. However, the signature
  verification can be omitted since it already is covered by the signed
  top-level Manifest."
- The S0 fix's test, `crates/sestante/tests/gemato.rs:161-182`
  (`signed_nested_manifest_is_accepted`): a tree whose `app/Manifest` is a
  clear-signed message verifies with exit 0; the docstring already cites GLEP 74
  and a gemato 20.15 probe.
- Behaviour: `manifest::parse` (`crates/sestante/src/applets/gemato/manifest.rs:43`)
  reads a signed Manifest at any level and records `signed`; `verify` only
  feeds the *top* Manifest's bytes to `sig::Env::check`
  (`crates/sestante/src/applets/gemato/verify.rs:181-195`), and nested Manifests
  are loaded and checked against their `MANIFEST` entry without a signature
  check (`verify.rs:227-269`). So a signed nested Manifest is accepted and its
  signature is deliberately not verified.

## The edit

Replaced the one sentence, minimal change, in place:

> A nested Manifest can also be signed; GLEP 74 allows the signature
> verification to be omitted because the signed top-level Manifest already
> covers it.

No other sentence in the note claims nested Manifests are never signed
(`grep -n sign docs/gemato.md` checked; line 22's "the top-level one carries an
OpenPGP signature" is about the required top-level signature and stays true).

## Verification

- `cargo fmt --check` — exit 0 (no Rust change).
- `python3 LLM/tools/check_links.py docs/gemato.md` — `0 broken link(s)`.

No suite run was needed: the change touches documentation only and no test,
fixture or product code.

## Concerns

None. The note is now consistent with GLEP 74, the S0 test and the code.

Status: DONE
