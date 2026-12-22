# crates/portuale/src/emerge_build/resume.rs
`--resume` entries and their repositories.

## fn resume_cpv
- Ports Portage's `_save_resume_list`, which only keeps `Package`s with `operation == "merge"` (`Scheduler.py:2414-2418`): an already-installed no-op, a blocker removal, or an entry with no visible candidate merges nothing. The up-front save and the per-merge shrink name every entry identically because the kind tag comes straight from the resolved source, the same tag `entries_not_merged` (`pretend.rs`) writes on the failure path.

## fn entry_repo
- `repo_name` is always `Some` for a merging entry (see `GraphEntry::repo_name`).

## fn resume_binary_repo
- Ports Portage's `depgraph.py::_loadResumeCommand`, which re-resolves a `["binary", root, cpv, "merge"]` resume item from its bintree (`pkg_type == "binary"` matches the binary tree only). The resumed `Package`, and the `(N of M) cpv::repo` line (`PackageMerge._make_msg`, `PackageMerge.py:25`, `pkg.cpv + _repo_separator + pkg.repo`), carries the binary's repository: the `Packages` index `REPO` field Portage's `bintree` surfaces as the package's `repository`.
- Pool order mirrors the resolver: the local `$PKGDIR` index first (Portage's `bintree.isremote` prefers a local file), then the configured remote binhosts in order (`find_remote_binpkg`). A record without `REPO` yields `"__unknown__"`, Portage's `portage.versions._unknown_repo`, exactly what `binary_candidates_from_index` (hence a fresh binary merge) reports for the same record.
- Backlog #186. `None` keeps the ebuild-repo fallback (the merge then reports it cannot locate the entry, same as a non-resume run).

## fn resume_entry
- `source` is the resumed mergelist entry's own recorded `ResumeEntryKind` (Portage's own `type` tag). `CandidateSource::Binary` always resolves from the local `$PKGDIR` (`remote_binary: false`); see `mtimedb.rs` for why re-deriving "was this fetched remotely" is not attempted.
- `repo_name` is re-derived because the merge progress lines print Portage's `cpv::repo` shape (backlog #177) and the saved resume list records only `cat/pkg-ver`. Same highest-priority tie-break `locate_candidate` uses. `None` when no repo carries the version anymore (the merge reports it cannot locate the ebuild, same as a non-resume run). For a resumed binary entry, `binary_repo` (`resume_binary_repo`, Portage's bintree re-resolution, backlog #186) wins; `None` keeps the ebuild lookup as the fallback.
- `run_merge_loop`'s `--keep-going` dependent-drop has nothing to key on (`--resume` does not pass `--keep-going`).

## fn resolved_features
- Ports Portage's `PORTAGE_LOG_FILE` (`PORTAGE_LOGDIR` unset means `${T}/build.log`, i.e. `${PORTAGE_BUILDDIR}/temp/build.log`; with `FEATURES=compress-build-logs`, `${T}/build.log.gz` -- `prepare_build_dirs.py`'s own `f"build.log{compress_log_ext}"`). Same precedence `ebuild_phases::features_string` uses for the phase-execution gates; `MergeOptions::features` when the caller resolved a config (#37 S2), else the raw process env (standalone `ebuild <file>` / tests).
- `pub(crate)` for the binary-merge digest-failure path (`emerge_getbinpkg`): Portage's `Binpkg` prepares the same builddir before `BinpkgVerifier` runs, so the failure log lives at this same path.

## fn boot_marks (#759)
- The plan's boot rows as `<cat>/<pf>` -> reduced flag, saved inside `mtimedb["resume"]` (see `mtimedb.md`, `type BootMarks`). `apply_boot_marks` rebuilds the marker on `--resume` only for a cpv listed twice (first row = boot; a single row is the pending definitive build), with an empty `declared_use`: only `plan_world` reads that field, and a resumed boot row never goes through it.

## fn cycle_break_marks, cycle_break_marks_in, apply_cycle_break_marks
- Portage 3.0.84 `--cycle-break`: the resume list stores `[[root, cat/pkg-ver, {"flag": bool}], ...]` under `mtimedb["resume"]["cycle_break"]` (`Scheduler.py`, `_save_resume_list`), keeping only packages whose mergelist has more than one ebuild copy of the same cpv, and `resume_depgraph` marks the first matching ebuild row transient (`depgraph.py`, resume loading).
- `cycle_break_marks` emits one `CycleBreakRecord` per transient row; `cycle_break_marks_in` keeps records for the same root whose package still has two ebuild copies; `apply_cycle_break_marks` restores the transient marker and reduced USE on the first ebuild row of a resumed list. `remove_merged_entry_with_cycle_break` drops the record when that transient row is merged (`Scheduler.py`, `_task_complete`).

## fn revalidate_rows, rows_broken_by_removals, rows_breaking_required_use (#1065, #1102)
- Every `--resume` checks the saved rows against the tree and configuration of that moment, as Portage's `_loadResumeCommand` / `_resume_depgraph` do (run in `ResolverPlayground`, 3.0.84): a row whose ebuild left the tree or is masked, or whose dependencies neither another row nor an installed package serves, is dropped, repeating to a fixpoint, under "dropped due to masking or unsatisfied dependencies". Portage skips a missing ebuild silently; portuale lists it (charter property 5). A new `REQUIRED_USE` failure refuses the whole resume, as Portage does. Before #1102 only `--skipfirst` re-checked, and only `RDEPEND`.
- A source row is checked for `DEPEND`, `BDEPEND`, `RDEPEND`, `IDEPEND`, `PDEPEND`; a binary row not for its build keys. `BDEPEND` and `IDEPEND` are also met by the running root `/`. An any-of group is met by one met alternative, `package.provided` serves, blockers are the blocker pass's job. A row on the same `category/package` serves only if its version and slot match (USE deps ignored).
- Conditionals need the full effective USE (`candidate_effective_use_flags`): the displayed set has no `elibc_*`, and reading it dropped half a real system (`virtual/libiconv`'s `!elibc_glibc?` branch).
- `--nodeps` (now saved in `myopts`, as Portage saves it) limits the check to availability and masking. Bootstrap and `--cycle-break` rows are not checked for dependencies or `REQUIRED_USE`: their reduced USE is on purpose. A binary row whose package is not in the local pool is kept.
- `rows_broken_by_removals` refuses a plan whose recomputed removals take a package a row needs (the parent the blocker pass cannot see).
- Separate from the `--keep-going` path (`met_by_installed_copy`), which works on resolver edges.
- Pins: `test_1102_resume_revalidates_rows.py`, `test_1064_cycle_break_merge.py::test_resume_skipfirst_drops_a_row_that_needed_the_skipped_one`.

## fn place_removals, planned_removals, planned_removals_notice (#1074)
- `place_removals` puts each recomputed removal right after the last merge row its `required_by` names (the blocker owner or the blocked merge row), else at the end.
- `planned_removals` writes the original plan's removals into `resume["planned_removals"]` (`cpv`, `reason` blocker or orphan, `by`, `by_version`). It is DIAGNOSTIC DATA ONLY: no code executes or replays it. A resume computes its removals afresh (`portage_repo::resume_blocker_removals`) and `planned_removals_notice` only compares the two for a stderr notice, in both directions, silent when they agree. An absent key (older file, or Portage's own re-save, which rebuilds `resume` from scratch) reads as no record; an empty list is a record of "no removal". A planned removal whose package is already gone is not reported (an earlier run did it).
- Portage reads only `mergelist`, `myopts`, `favorites`, `binpkgs` and `cycle_break` from `resume` (`actions.py` validation, `depgraph._loadResumeCommand`) and rebuilds the whole object in `_save_resume_list`, so the unknown key is ignored and dropped by Portage's next save.
