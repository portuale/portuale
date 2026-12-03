# 02.947 S0c — thick-fixture census (no product code)

Predicate (mirrors the S1 `check_tree_digests`): thick repo only
(`thin-manifests` absent or not `true`); `DIST` entries ignored;
dot names and `Manifest` itself skipped on disk; `files/` walk skips
dot names, `CVS`, `digest-*`; `IGNORE` Manifest lines honour enclosing
dirs/files; every other on-disk file must have an `EBUILD`/`MISC`/`AUX`
entry with matching size and hashes, and every such entry must exist
on disk; a package directory with no `Manifest` at all fails.

Method: throwaway `python3 -I` census script over every candidate repo
under `../pmtest/fixtures` (`/tmp/opencode/926-956/census.py`, not
committed); hashes verified with `hashlib` (`BLAKE2B`/`SHA512`, others
via `hashlib.new`, unknown names skipped). Rust test scratch repos
are built in `crates/portuale/src/ebuild_digest.rs` (`Scratch::thin`
with `thin-manifests = true`, `Scratch::thick`/`signed` with
`profile-formats = portage-2` and no thin key, i.e. thick) plus
`sestante` `crossdev.rs` (`thin-manifests = true`, thin).

## Result: every thick fixture package dir would fail

No fixture was weakened; repairs (regenerating Manifests) belong to
part B with `fixture-smith` guidance.

| repo (fixtures/) | thin? | pkg dirs | with Manifest | without (missing-Manifest fail) |
|---|---|---|---|---|
| `repo` | no (`profile-formats = portage-2`) | 1199 | 7 | 1192 |
| `overlay` | no (no layout.conf; thick by default) | 13 | 0 | 13 |
| `independentoverlay` | no (no layout.conf) | 2 | 0 | 2 |
| `layoutmasteroverlay` | no (`masters = overlay`, no thin) | 1 | 0 | 1 |
| `repnamerepo` | no (`aliases = repnamesection`, no thin) | 1 | 0 | 1 |
| `repo-341`, `repo-341-formats`, `repo-348`, `repo-355`, `repo-p571`, `overlay-p571`, `global-updates/repo` | **yes** (`thin-manifests = true`) | — | — | skipped, not checked |
| `manifest-signed` | no layout, 0 package dirs | 0 | 0 | not a package repo |
| `helpers` | not a repo (no `profiles/repo_name`) | 1 false positive (`gpkg/metadata`) | 0 | not a package repo |

The 7 `repo` package dirs that *do* ship a `Manifest`
(`dev-libs/fakedistdirpkg`, `fetchrestrictpkg`,
`fetchrestrictmissingpkg`, `restrictmirrorpkg`, `verifiedfetchpkg`,
`p863fetch`, `fetchrestrictsatisfiedpkg`) are `DIST`-only Manifests
(e.g. `p863fetch/Manifest` lists only two `DIST` lines); the ebuild
itself is unlisted, so each fails with `not listed in the Manifest`
for its own `.ebuild` — verified by the census script, which reported
e.g. `dev-libs/p863fetch: UNLISTED p863fetch-1.0.ebuild (would fail)`
and the same for the other six. No `MISC`/`AUX` mismatch or
listed-but-missing case was found beyond that: the dominant failure
mode is a missing Manifest (1192 + 13 + 2 + 1 + 1 package dirs), then
`DIST`-only Manifests (7 package dirs).

First 20 `repo` package dirs without a Manifest (1192 total):
`app-arch/libarchive`, `app-emulation/buildah`,
`app-emulation/libpod`, `app-misc/A`, `app-misc/B`, `app-misc/C`,
`app-misc/Cor`, `app-misc/D`, `app-misc/E`,
`app-misc/abicondcons`, `app-misc/abicons`, `app-misc/abiforce`,
`app-misc/abiprov`, `app-misc/ambigpkg`, `app-misc/bar`,
`app-misc/bdcons`, `app-misc/bdprov`, `app-misc/f484-mime`,
`app-misc/foo`, `app-misc/g216top`, …

`overlay` (13): `dev-libs/mastermaskedpkg`,
`mastermaskedthenoverlayunmaskedpkg`, `overlaymakedefaultpkg`,
`overlaymaskedpkg`, `overlaymaskedthenunmaskedpkg`, `overlaynewerpkg`,
`overlayonlypkg`, `overlaytiepkg`, `overlayuseenablepkg`,
`overlayuseforcepkg`, `overlayusemaskpkg`, `tworepoowner`, `w701lowhi`.
`independentoverlay` (2): `independentmastermainonlypkg`,
`independentmasteroverlaypkg`. `layoutmasteroverlay` (1):
`layoutmasterpkg`. `repnamerepo` (1): `repnamepkg`.

## Resolution (part B, owner decision 2026-12-02)

The five thick repos above go thin (`thin-manifests = true`) instead
of regrowing ~1200 Manifests; the thick path is covered by one
dedicated fixture. What became thin, and why it cannot disturb
masters/profile behaviour:

- `repo`: `metadata/layout.conf` gains `thin-manifests = true`,
  keeping `profile-formats = portage-2`. The `manifest_settings`
  reader keys each setting independently, so no other key changes
  meaning.
- `layoutmasteroverlay`: same key appended, keeping `masters =
  overlay`, `repo-name = layoutrenamed`, `aliases`. Masters resolve
  three-tier (repos.conf wins over layout.conf over the main-repo
  default), and the thin key is not in the masters tier.
- `repnamerepo`: same key appended, keeping `aliases =
  repnamesection`.
- `overlay`, `independentoverlay`: new `metadata/layout.conf` files
  holding only `thin-manifests = true`. No masters tier changes:
  `[independentoverlay]` sets `masters = overlay` in repos.conf
  (wins regardless); `[overlay]` has no repos.conf masters and no
  layout masters either way, so the implicit main-repo default
  applies exactly as with the missing file. Name resolution is
  untouched (section names; `independentoverlay` has no
  `profiles/repo_name` and keeps none).
- No repo's thick/thin state is itself under test: the suite pins
  masters, aliases and repo names (e.g. `portageq` repo-list tests,
  `::layoutrenamed` / `::repnamefromfile` CASES rows), never digest
  behaviour of these repos. The only digest-behaviour pins
  (`digest-expected/`, `manifest-signed`) use scratch or dedicated
  trees, not these repos.

The dedicated thick fixture is `fixtures/thickmanifest`
(`[thickmanifest]`, priority 70, `repo_name` "thickmanifest"):
`dev-libs/treecheckok` (control: complete digest-generated
Manifest, merges), `dev-libs/treecheckabort` (post-digest
`metadata.xml`, unlisted MISC, merge aborts), and
`dev-libs/treecheckauxabort` (post-digest `files/extra.patch`,
unlisted AUX, merge aborts). Each Manifest is real `portuale ebuild
digest` output (EBUILD + MISC + AUX, `BLAKE2B SHA512` from the
default `manifest-hashes`); each ebuild has a `metadata/md5-cache`
entry with its real MD5. Package names were collision-checked
against the shared repos before filing (no other `treecheck*`
anywhere). Registered in the shared `repos.conf` so the contract
suite's CASES row (rc-0 pretend) and the real-merge abort pin both
resolve it; `get_repos`'s exact-order pin was updated for the new
section.

Stays uncovered on purpose: `--buildpkgonly` source builds and the
up-front `pkg_pretend` pass do not pass either merge funnel, so a
thick broken tree is not checked there (residue, proposed #957).
`repo-341`-family, `repo-348`, `repo-355`, `repo-p571`,
`overlay-p571`, `global-updates/repo` were already thin and are
untouched.
