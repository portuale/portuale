# crates/portage-repo/src/resolve/installed_meta.rs
Installed packages' metadata as the resolver sees it: raw vdb records vs the dynamic-deps overlay.

## enum InstalledMetaLayer
- Portage `Package._raw_metadata` vs `Package._metadata` for an installed package. `Raw` is the vdb record verbatim. `Effective` is what Portage `FakeVartree._apply_dynamic_deps` (`_emerge/FakeVartree.py:146-191`) leaves behind: the live ebuild metadata for the five `*DEPEND` keys, with the vdb's own built slot-operator atoms appended back on (backlog #25 S1b; the Phase 5 S1 removal's "deliberately not ported" EAPI gate is what makes the append safe -- see `installed_dep_string`).
- With `--dynamic-deps=n` (`dynamic_deps == false`) the two collapse into one -- Portage never installs the wrapper then (`FakeVartree.py:85-91`).
- The live-ebuild-gone arm is Portage's `_DynamicDepsNotApplicable` fallback: `Raw` plus the global package-move updates (`perform_global_updates`, `FakeVartree.py:184-191`). The same fallback runs when either EAPI is unsupported (`FakeVartree.py:158-162`).

## fn live_metadata_for_installed
- Portage `FakeVartree._aux_get_wrapper` (`FakeVartree.py:136`), which passes `myrepo=pkg.repo` (the vdb-recorded `repository`) straight to `portdb.aux_get`, so the dynamic-deps view of an installed package always comes from the repo it was built from, never from a repo-priority search. `None` when the version is gone from the recorded repo (Portage's `_DynamicDepsNotApplicable` fallback: the caller reads the raw vdb record instead).
- Two deliberate narrowings, both documented at the call sites' shared shape: when the vdb carries no `repository` file (minimal fixture vdbs predate it -- e.g. `samepkg-1.0` has only `CATEGORY`/`SLOT`) or the recorded repo is no longer configured, this falls back to the pre-#86 `list_candidates` priority search instead of failing -- stranding every installed package's metadata on a removed repo (or regressing every repo-less fixture vdb to the Raw view) is the worse failure. Every `installed_dep_string` call site reads through this one helper, so the four paths can never disagree on which repo is authoritative (backlog #86).

## fn installed_walk_metadata (#360 S4)
- The metadata view an installed package's own deps walk against: the live ebuild view above while the version still has an ebuild, else the vdb-recorded `*DEPEND` snapshot (global package moves applied, like the `live: None` arm of `installed_dep_string`) for an installed-only package. Portage walks the vardb in both cases (`_iter_match_pkgs_any` walks the installed db; S0 `s0-e-gbapp-pvuD` walks installed-only `pg34-gone`'s `RDEPEND`). Both installed-walk sites (`enqueue_dependencies`, `enqueue_installed_deps`) read through this one helper, so the queued children and the `--debug`/`--tree` `deps` display can never disagree.

## fn built_slot_operator_atoms
- Portage `find_built_slot_operator_atoms(pkg)` (`portage/dep/_slot_operator.py:24-38`): every atom in one raw (vdb) `*DEPEND` string whose `Atom.slot_operator_built` is true -- `:=` **with a sub-slot** (`foo/bar:0/1=`; a plain `foo/bar:2=` is *not* built, `portage/dep/__init__.py:2156-2162`) -- flattened against the package's recorded (`vdb/USE`) flags, in `use_reduce` order. The append at `FakeVartree.py:180` is what makes the default `--dynamic-deps` mode see vdb-only built bindings at all; without it a consumer whose ebuild dropped the `:=` silently stops pulling the built binding. A `use_reduce` failure reads as no built atoms, like Portage's `except InvalidDependString` arm (`FakeVartree.py:172-173`).

## struct InstalledDepStringArgs
- `live` is the repo's current md5-cache metadata for this exact `cat/pkg-version` (`None` when the version is gone from every repo; `enqueue_dependencies` used to return early when its own cache read failed, but since #360 S4 the installed walk synthesizes the vdb snapshot instead -- see `installed_walk_metadata`).
- `memo` caches the **Effective** result only, per pass. Portage applies the overlay once per installed instance (`FakeVartree.dynamic_deps_applied`) and is explicit that a second application is a bug; a per-pass cache is the portuale counterpart (the walk re-runs per backtracking pass, and Portage's `frozen_config` would keep the first overlay across them). The key stays valid with the overlay inputs: `ignore_built_slot_operator_deps` is a run-constant CLI flag, and both EAPIs are stable per `(category, package, version)` within a run.

## fn installed_dep_string
- One installed package's `*DEPEND` string for `key`, at `layer` -- Portage `Package._raw_metadata[key]` vs `Package._metadata[key]`.
- `memo` is keyed `(category, package, version, key)` and caches the **Effective** result only, per pass.
- The EAPI gate is Portage `FakeVartree.py:158-162` (`portage.eapi_is_supported` on both EAPIs, with Portage `vartree.py:1054-1055`'s missing-EAPI-reads-as-`"0"` normalization).
- One shared view for the four installed-metadata readers (`reverse_dependency_constraints`, `collect_unwalked_installed_blockers`, the `--deep` walk, `enqueue_dependencies`): no second copy (A1-A4). Every arm below is Portage `FakeVartree._apply_dynamic_deps` (`lib/_emerge/FakeVartree.py:146-191`), backlog #25 S1b:
- no live metadata, or either EAPI unsupported (`:148`, `:158-162`): Portage's `_DynamicDepsNotApplicable` fallback (raw record + global package moves). A missing vdb `EAPI` file reads as `"0"` exactly like Portage `vartree.py:1054-1055`, so EAPI-less fixture vdbs (107 of 114 installed rows) take the `slot_operator`-absent arm below and read live, byte-identical to before S1b.
- `ignore_built_slot_operator_deps` (Portage `--ignore-built-slot-operator-deps`, `:166-168`), or an installed EAPI without `:=` support (`_get_eapi_attrs(pkg.eapi).slot_operator`, `:168-169`): the live ebuild string stands alone.
- `IDEPEND` from a live EAPI without `idepend` support (backlog #194; Portage `bin/ebuild.sh` unsets it, `portage/eapi.py:135`): `""`. The vdb's own record needs no gate (an EAPI-7 build never wrote an `IDEPEND` file); only the live-ebuild overlay does.
- otherwise the vdb's own built `:=` atoms for this key are appended to the live string (`:175-180`); when the live EAPI itself lacks `:=` support the whole overlay is void (`:176-178`, raw fallback).

## no gate (#571, deliberate)
- Vdb-anchored addressed read of an installed package's own metadata (`aux_get` analog); installed categories come from vdb contents, never the file.

## fn live_metadata_from_recorded_repo
- The first half of `live_metadata_for_installed`: the recorded repo only, no priority-search fallback. Depclean/prune use it (see the depclean note, `DepMetaCache`); the resolver keeps the fallback.

## the memo key
- #1111: the key starts with the vdb root. Without it the running root's walk of an installed package read the dependency strings cached for the target root's instance of the same version.
