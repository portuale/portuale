# crates/portage-repo/src/maintainers.rs
Shared `metadata.xml` maintainer reader (#923 S1): one parser for the tree-applet e-mail lists, the `equery meta` lines, and the future `pquery --maintainer-email` filter.

## struct Maintainer
- One `<maintainer>` block: trimmed `<email>` (`""` when absent), plus `<name>`/`<description>` only when present and non-empty. Entities resolved by `strip_tags`, same as the old `meta.rs` `tag_body`.
- `line(long)` renders the old `meta.rs` `maintainer_lines` format exactly: `email`, or `email (name) - description` with absent parts skipped.
- No per-entry herd field: `<herd>` is a package-level sibling element (S0's scratch fixture puts `<herd>testherd</herd>` beside `<maintainer type="person">`), not per-maintainer data, so herds get their own function below.

## fn maintainers
- Every `<maintainer>` block in document order, `<upstream>` entries included -- this matches the old `treekw.rs:250` regex pair, which scanned the whole file. Callers wanting the package's own entries strip upstream first (see `without_upstream`).
- Portage `bin/portageq`, pquery legs 1089-1270: `MaintainerEmailMatcher` matches `<maintainer>` e-mails only, and `match_orphaned` is `not maintainers()` (`LLM/evidence/02.923/before.txt` legs 1-5; decision in `../evidence/02.923/decision.txt`). There is no herd search -- a bare herd word becomes a package-name atom (leg 3).

## fn maintainer_emails
- The old `treekw.rs:250` behavior, now a projection of `maintainers`: blocks without an address are dropped (the old regex `filter_map` never yielded them, while the old `meta.rs` loop pushed `""`). `treekw.rs` re-exports this as `maintainers`, so `epkginfo`/`qkeyword`/`imlate` keep calling `treekw::maintainers` unchanged.
- Two pathological-input deltas vs the old regex pair, both unobservable on real trees: e-mail entities are resolved (`&amp;` etc., as `meta.rs` always did), and a self-closing `<maintainer/>` no longer swallows text up to the next `</maintainer>`.

## fn herds
- The top-level `<herd>` names in document order. Nothing in S1/S2 needs them (no herd option exists per S0); exposed so the reader covers name+email+herd per plan 02.923 without a second parser later.

## fn without_upstream
- Moved verbatim from `crates/sestante/src/applets/equery/meta.rs` (the old `meta.rs` `maintainers` stripped upstream before parsing; `upstream()` still lists upstream entries separately via `maintainer_lines`).

## history
- S1 lifts `treekw.rs:250` (`maintainers`, e-mail regexes) and `equery/meta.rs:428` (`maintainers`/`maintainer_lines`, name+description lines) into this module without behaviour change: `cargo test --release -p sestante` stays green with no output change, and the old `meta.rs` `without_upstream` is deleted at the move (single copy).
- The generic scrapers (`raw_block`, `blocks`, `tag_body`, `strip_tags`) are duplicated from `meta.rs` rather than shared: `meta.rs` still needs them for `<upstream>`/`<use>`/`longdescription`, and S1's scope is the maintainers reader only.
