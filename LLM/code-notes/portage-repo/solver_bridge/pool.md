# crates/portage-repo/src/solver_bridge/pool.rs
Lazy repo, vdb and binary fact loading, candidate pool options and the LazyRepo reachability closure.

## struct LoadedVersion
- Parsed dep trees per class (DEPEND, RDEPEND, BDEPEND, PDEPEND, IDEPEND in that order) plus identity back into `GraphEntry` fields.
- S9 (#363/#364/#365): new `required_use` field (raw `REQUIRED_USE` from the md5-cache; vdb `REQUIRED_USE` for installed-only records, empty when absent) for the post-solve abort validator. The engine still never sees it (`version_row` keeps passing `None`).

## fn referenced_cpns
- Blockers included.

## struct LazyRepo
- `Clone` shares nothing but copies the memoized maps (cheap: the closure is fully loaded at `build` time): the provider takes one copy while the `Plan -> GraphResult` mapping keeps the other, so USE computed during the solve stays cached provider-side and only the selected versions re-resolve mapping-side. The `Categories` handle is `Rc`-shared, so clones (and the default walk's re-pass) keep one warning record.

## impl LazyRepo::build
- Installed CPNs load for favored-version registration and upgrade comparison, but their dep cones are not expanded; nothing explores them unless the target cone reaches them, in which case the target expansion loads them anyway. Loads are md5 read + parse, no USE, per visited `cat/pkg`.
- #34 S2: new `seeds_first` parameter. Queued last, the expanding seeds (and their transitively pushed refs) all pop before any shallow installed entry (LIFO), so a CPN that is both a seed and installed expands instead of loading shallow. Before, an installed target never expanded and its deps stayed outside `closure` (D-closure: `pg-closure dev-libs/pg34-arg shallow` with no `expanded` line, so `pg34-new` never entered the slot map). Pubgrub passes true; until #755 resolvo passed false so its pool — and its output — did not move (measured identical on pg34-arg/pg34-app before/after). #755 deleted the resolvo backend, the only `seeds_first = false` caller and the `s6_closure_skips_vdb_expansion_for_resolvo_order` pin with it; `seeds_first` stays a parameter, always true in production. Expanding installed cones under deep stays S3's (S2's only deep mode is `-e`, whose rebuild set already covers every installed cpv).
- #34 S3: `vdb_expand` (`seeds_first && deep`, so non-deep pubgrub keeps the old order): shallow installed CPNs additionally expand from their vdb deps (`installed_dep_strings`, both conditional branches), and referenced repo-backed CPNs queue expanding. (Until #755 the gate also held the deleted resolvo `false` path on the old order.) Without it an installed-only dep's own dep (pg34-gone → pg34-gextra) never enters `closure`, so the unslotted dep misses the slot map and the crate's stub stays a leaf. Portage: the `_too_deep`-gated walk reaches the same cone (`depgraph.py:7359-7375`).
- #767 (2026-11-16): the `seeds_first` parameter is deleted; the two bullets above describe its history (superseded). `build_relaxed` now always queues the shallow installed entries first and the seeds last, and `vdb_expand` is just `deep || emptytree`. Deleted as dead code: no `false` caller survived #755 (and the former `LazyRepo::build` wrapper went with #761), so the `else` queue arm and the `seeds_first &&` factor were unreachable. Fingerprint evidence: `LLM/evidence/02.767/`.

## impl LazyRepo::load_versions
- 2026-12-27: returns an `Rc`. It is asked for once per atom of every candidate, and each answer used to copy every version with its parsed dependencies. Together with `InstalledPackage::is_cp` (no `format!` per installed package per atom) `--solver=pubgrub -puDvN @world` on this host went from 43.3 s to 18.3 s with the same plan (branch point `db039e29a`: 25.4 s). The new cost since then was `without_unsatisfied_binary_build_deps`, which scans the installed packages for every build-time atom of every binary.
- #430 S1 (2026-11-10): under `--usepkg`/`--usepkgonly` `add_binary_versions` runs the walk's own `collect_binary_candidates` (respect-USE, user-patches, changed-deps, equivalent-ebuild visibility, exclude/include) over the cp's ebuild candidates, keeps the visible binaries, and lets each replace the ebuild record of its version (Portage takes the binary at a same-version tie). A binary record carries `BinaryFacts` (baked USE, remote, BUILD_ID/TIME, SIZE, and for #1393 the index `PATH`/`MTIME` for the already-downloaded check): `use_of` returns the baked USE instead of recomputing, and the entry reports `Binary`, the `g` flag and the remote download size.
- #430 S3 (2026-11-10): `LazyRepo.ebuilds` is false under `--usepkgonly` or the explicit `=n` spelling (`globals::ebuild_db_dropped`, Portage's `dbs` construction): `load_versions` offers no ebuild records and `add_binary_versions` starts from an empty ebuild list, as the walk's `resolve_pretend` does, so the equivalent-ebuild and respect-USE comparisons see none. Installed records are unaffected. Pin: `test_pubgrub_usepkgonly_drops_the_ebuild_pool`.
- #430 S2 (2026-11-10): a binary record's DEPEND/BDEPEND (parsed and raw) are blanked unless `with_bdeps`, so neither the engine, the blockers nor the merge-order edges see them (Portage: `depgraph.py:4194-4216`, built and not bdeps; `--usepkg` turns the `auto` default off). `resolve_pubgrub_unstale` re-solves while `stale_built_binaries` finds a planned binary whose recorded `:S/SS=` atom names a sub-slot the plan leaves differently (provider in the plan, else the vdb): that binary's cpv goes into `PoolOpts.masked_binaries`, the pool is rebuilt and the ebuild of the version is offered instead (at most `STALE_BINARY_MAX_ROUNDS`). Approximations: every `||` alternative counts, so a binary Portage would keep may be masked (the plan stays sound); not applied under `--usepkgonly`, which has no ebuild to fall back to. Walk analogue: `slot_operator_mask_built` backtrack. Pins: `test_pubgrub_masks_a_binary_whose_built_slot_operator_dep_went_stale`, `test_pubgrub_drops_a_built_packages_build_time_deps`.
- The walk resolves from a visibility-filtered pool; the bridges get the same pool (keyword/license/mask/PROPERTIES/RESTRICT acceptance via the walk's own `is_visible`).

## impl LazyRepo::use_of
- History: parked-bridge memo keeps its own copy (cold path; one clone per miss, as before #103).

## impl LazyRepo::installed_dep_strings
- #34 S3: the default resolver's own dynamic-deps reader (`live_metadata_for_installed` for the recorded repo, never a priority search, plus `installed_dep_string` at the `Effective` layer with the request's `dynamic_deps`/`ignore_built_slot_operator_deps` flags) instead of a second derivation. One shared view, so the bridge can never disagree with the walk about what an installed cpv depends on. Portage: FakeVartree.py, `_apply_dynamic_deps`.
- Per-run memo (`installed_dep_memo`, keyed `(category, package, version, key)` like the walk's pass memo) on `LazyRepo` next to `root`/`dynamic_deps`/the ignore flag, so `build` (closure expansion), `versions_for` and the mapping share it; `Clone` copies it like the other memoized maps.

## impl LazyRepo::installed_record
- #34 S3: an installed version absent from the repo as a `LoadedVersion` (vdb `SLOT` via the shared `split_slot`, vdb `IUSE`/`repository`, empty keywords, vdb dep strings parsed like `load_versions`). `None` for a missing vdb entry (`CATEGORY` empty) or an unparsable version. The raw record stands with moves applied when no live ebuild exists (`installed_meta.rs:126-130`).

## fn version_row
- #34 S3: the `(Cpv, PackageVersions)` row constructor both `versions_for` arms share (repo-present and installed-only): slot/sub-slot, repo, IUSE with `+`/`-` defaults, the five classes in DEPEND/RDEPEND/BDEPEND/PDEPEND/IDEPEND order. Pure move of the old inline block; `None` for an unparsable cpv as before.

## fn closure_seeds
- Same construction as `ResolveCtx::top_level_cps`.

## fn newest_installed
- Uncomparable versions keep the first (stable, deterministic).

## gate threading (#571)
- `LazyRepo` owns `categories`/`config_root`/`warned` (built in `build()` from the request) with a `gate()` accessor; all seven lookup sites plus `cp_exists` gate on it. `bridge_slot_operator_rebuilds` takes `&LazyRepo` for its gate. `masked_candidates_for_atom`, `suggested_parent_use_candidate`, `parent_use_state`, `use_unsat_candidates_for_atom` and `pkg_use_display_for` use `lazy.gate()`.

## fn LazyRepo::build_relaxed (#761)
- `LazyRepo::build` (the test-only wrapper that fixed the default pool options; #755 removed its last production caller, the resolvo backend) is gone: `Self::build_relaxed` is the one constructor, and the tests build through their own `lazy_closure` helper. The old `Self::build` doc said the closure is rebuilt per relax level, which now sits on `build_relaxed`.

## fn count_version_deps
- #982: the `deps` half of the bridge counter, kept out of the two `out.push` call sites so the tally is one rule. It reads the row the bridge is about to hand the engine, never the resolver's own state.
