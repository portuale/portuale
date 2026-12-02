# crates/portuale/src/manifest_check.rs
GLEP 74 tree verification before a phase (#947 S1, standalone path).

## module
- One function, `check_tree_digests(pkg_dir, manifest)`, implementing GLEP 74
  "File verification" rules 1-3 for the package directory: every on-disk
  tree file must be listed with matching size and checksums, every listed
  `EBUILD`/`MISC`/`AUX` entry must exist, `IGNORE` and dot names always
  succeed, a thick directory with no Manifest at all fails. `DIST` stays in
  the fetch path. Portage hints only: `digestcheck.py`, `manifest.py:669-689`
  (`checkFileHashes`), `doebuild.py:1001-1040`.
- Owner decision (02.947): GLEP 74 always, no strict opt-out. Portage lets an
  unlisted `metadata.xml` pass even under strict and only warns about unlisted
  EBUILD/AUX files without strict; both differences are recorded quirks (part
  B writes them to `LLM/portage-quirks.md`), and `strict_off_still_checks`
  pins the unconditional behavior.
- Skips: outside any repository (no `profiles/repo_name` ancestor), thin
  repos, and `use-manifests = false` — GLEP 74 rule 3 applies to the Manifest
  that is supposed to list the file. GLEP 82 says `use-manifests = true`
  means "created but mismatches ignored"; the code verifies it anyway (owner
  decision "GLEP 74 always" wins over GLEP 82's leniency), and only `false`
  skips.
- `AUX` names are the `files/`-relative form Portage writes (bare `p.patch`,
  never `files/p.patch`; see `digest-expected/thick.Manifest`); `IGNORE`
  paths are Manifest-dir-relative per GLEP 74 (`IGNORE files/extra.patch`),
  with the bare `AUX` form also honored.
- The on-disk enumeration mirrors the digest writer (`package_files`,
  `walk_aux`: dot/`Manifest`/`CVS`/`digest-` skips) so what `digest` writes is
  exactly what the check accepts; `ebuild_digest` green confirms it.
- `verify_digests` does the content re-hash (size first, then the ten-hash
  table, unknown names skipped), so the check shares the Manifest hasher and
  adds no second one. Signed Manifests parse like the digest keep-path
  (armor dropped); unsigned ones refuse a foreign tag naming the line.

## fn route_needs_tree_check
- Checked: `Phase`, `Standalone`, `Merge`, `Package`, `Instprep`,
  `Fetch`/`Fetchall`, `Nofetch` (they read the package directory). Skipped:
  `Digest` (writes the Manifest), `Help`, `Clean` (read no tree file),
  `Qmerge` (image already built), `Unmerge` (installed package), `Refused`.
  `--skip-manifest` skips the whole check at the `ebuild.rs` call site.
- Exactly two lexical `check_tree_digests` sites, never the shared lower
  function: `ebuild.rs` before the command loop (this slice) and the
  `check_source_build` helper in this module. The helper is called from
  every source-build funnel — `build_one_source_entry` (the `-jN` and
  captured-serial path, `scheduler.rs:96`), `merge_one_source_entry` (the
  foreground serial loop; S0d named only the first, but the default `-j1`
  run takes the second), and `run_buildpkgonly` (the image is built from
  the package tree too) — after the pre-build `clean`, before the `install`
  chain. `run_qmerge` never passes through these funnels, so binary/image
  merges are unchecked. The up-front `pkg_pretend` pass runs before the
  guard by design (recorded as residue #957).

## tests
- Twelve tests on scratch thick repos, each grounded in the S0 predicate
  (`LLM/evidence/02.947/README.md`) plus the owner decision; the unlisted
  `metadata.xml` case records the Portage difference inline.
