# S0.2 — #957: thick-fixture census, re-run

Predicate unchanged from `LLM/evidence/02.947/fixture-census.md`: thick repo
only; `DIST` entries ignored; dot names, `Manifest` and (in `files/`) `CVS`
and `digest-*` skipped on disk; `IGNORE` lines honoured; every other on-disk
file needs an `EBUILD`/`MISC`/`AUX` entry with matching size and hashes; every
such entry must exist on disk; a package directory with no `Manifest` fails.

Method: throwaway `python3 -I` script (kept at `/tmp/opencode/957-s0/census.py`,
not committed), mirroring `check_tree_digests` / `disk_files` / `walk_aux` /
`read_tree_manifest` / `is_ignored` in
`crates/portuale/src/manifest_check.rs`. A directory counts as
a repository exactly where the product does: the nearest ancestor carrying
`profiles/repo_name`. `thin-manifests = true` (case-insensitive) and
`use-manifests = false` skip. Hashes are recomputed with `hashlib`
(`BLAKE2B` blake2b-512, `BLAKE2S`, `MD5`, `RMD160`, `SHA1`, `SHA256`,
`SHA512`, `SHA3_256`, `SHA3_512`, `WHIRLPOOL`); unknown names are skipped, as
`verify_digests` does. Raw output: `captures/census.out`.

## Result

```
SKIP global-updates/repo: thin=True use-manifests=True pkgs=4
SKIP overlay: thin=True use-manifests=True pkgs=13
SKIP overlay-p571: thin=True use-manifests=True pkgs=0
SKIP repnamerepo: thin=True use-manifests=True pkgs=1
SKIP repo: thin=True use-manifests=True pkgs=1204
SKIP repo-341: thin=True use-manifests=True pkgs=17
SKIP repo-341-formats: thin=True use-manifests=True pkgs=0
SKIP repo-348: thin=True use-manifests=True pkgs=63
SKIP repo-355: thin=True use-manifests=True pkgs=18
SKIP repo-p571: thin=True use-manifests=True pkgs=4
THICK thickmanifest: pkgs=3 failing=2
  FAIL thickmanifest/dev-libs/treecheckabort: UNLISTED metadata.xml
  FAIL thickmanifest/dev-libs/treecheckauxabort: UNLISTED files/extra.patch
TOTAL failing thick package dirs: 2
```

| repo (fixtures/) | thin? | package dirs | failing |
|---|---|---|---|
| `repo` | yes | 1204 | skipped |
| `overlay` | yes | 13 | skipped |
| `overlay-p571` | yes | 0 | skipped |
| `repnamerepo` | yes | 1 | skipped |
| `repo-341` | yes | 17 | skipped |
| `repo-341-formats` | yes | 0 | skipped |
| `repo-348` | yes | 63 | skipped |
| `repo-355` | yes | 18 | skipped |
| `repo-p571` | yes | 4 | skipped |
| `global-updates/repo` | yes | 4 | skipped |
| `thickmanifest` | **no** (dedicated thick fixture) | 3 | 2 (both by design) |

`overlay-p571` and `repo-341-formats` have no ebuild-bearing package dir of
their own (their categories are covered by `repo-p571` / `repo-341`); they are
listed for completeness. `independentoverlay` and `layoutmasteroverlay` have no
`profiles/repo_name`, so the product's `repo_root_for` treats their packages as
outside any repository (skip); both also carry `thin-manifests = true`.
`manifest-signed` has no layout and no package dirs; `helpers` is not a repo
(its `gpkg/metadata` directory is the 02.947 false positive, not a package).

## Are the two failures the expected ones?

Yes. They are the 02.947 negative controls in the dedicated thick fixture, not
fixture breakage:

- `dev-libs/treecheckabort` — `metadata.xml` added after the digest;
- `dev-libs/treecheckauxabort` — `files/extra.patch` added after the digest.

The control `dev-libs/treecheckok` passes (`failing=2` of 3). The product
agrees with the census predicate on all three; `portuale ebuild <ebuild> setup`
with a fresh `PORTAGE_TMPDIR` gives:

```
=== treecheckok ===
rc=0
=== treecheckabort ===
!!! .../treecheckabort/metadata.xml: not listed in the Manifest (.../treecheckabort/Manifest)
rc=1
=== treecheckauxabort ===
!!! .../treecheckauxabort/files/extra.patch: not listed in the Manifest (.../treecheckauxabort/Manifest)
rc=1
```

(`captures/census-product-crosscheck.txt`.) These two packages exist to make
the tree check abort; "repairing" them would delete the pin. No fixture was
changed in S0 and the predicate was not weakened.

## Conclusion

Zero **unintended** failing thick package dirs. The only failures are the two
deliberate abort controls, already exercised by the contract suite. S2a's
change to the on-disk enumeration (if any) must be followed by a re-run, as
the plan requires; the current code returns the same set the census used.
