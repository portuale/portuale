# crates/portuale/src/pretend/removal/unmerge.rs
`--unmerge`: listing and removing installed packages.

## fn still_listed_parents
- Ports Portage's `unmerge.py:355-447` "still listed in the following package sets" check. The sets are the user-editable `installed_sets` (`EditablePackageSet`s reached via `world_sets`). Minus rule: Portage's `unmerge.py:421-441` `higher_slot` (`pkg.slot_atom != inst_pkg.slot_atom` after the descending-order `pkg >= inst_pkg` break -- removing this version leaves that set satisfied). Shared by `run_unmerge_pretend` and `run_prune_pretend`, matching Portage's own single `_unmerge_display` handling every `unmerge_action`.

## struct RunUnmergePretendArgs
- `action`: Portage's `unmerge_action` -- threaded into the messages via Portage's `f"... {unmerge_action}"`. `--rage-clean` only differs by skipping `CLEAN_DELAY` + prerm/postrm.
- `clean_world`: Portage's `unmerge()` `clean_world = myopts.get("--deselect") != "n"` (`unmerge.py:600-601`). `-C`/`--rage-clean` pass `!deselect_n`; `--depclean` passes its own `deselect` (`!deselect_n`); `--prune` stays true. False skips both per-package `deselect_from_world` and the active-set removal from `world_sets` (backlog #1332, `g18_sel` `deselect-n`).
- `repos`: threaded into the post-removal GLEP 42 count notice (backlog #196 fix round 1: Portage's `post_emerge` after uninstall actions, `actions.py:4164-4175`).
- `preserve_order`: Portage's `_unmerge_display` `ordered` flag (`unmerge.py:459`). Only `--depclean`'s own topologically-sorted cleanlist sets this (`run_depclean_pretend`).
- `pretend`: `false` for a Portage `emerge -C <atom>` (no `--pretend`).
- `ask`: `--ask`/`-a` prompt `Would you like to unmerge these packages?` (Portage's `unmerge.py:621`).
- `shell`: `--shell bash|brush`, including the `FEATURES=unmerge-backup` `quickpkg`.
- `debug`: `--debug`/`-d`, including the `unmerge-backup` `quickpkg`.
- `quiet` / `noinfo`: Portage's `--quiet` (`noiselimit < 0`, `actions.py:3907-3908`); `noinfo` is the resolved-config `FEATURES` read (`config_features_list`).

## fn set_refuses_unmerge (#1319)
- Backlog #1319 (2026-12-26): `run_unmerge_pretend` refuses a `@set` target in `set_refuses_unmerge` when `safety_note` is true (top-level `-C`/`--unmerge` and `--rage-clean`, never the `--depclean`/`--prune` display reuse). Prints `emerge: the given set '<name>' does not support unmerge operations` plus a hint naming package atoms and custom sets, and exits 1 before the safety note, header or any removal.
- Portage grounding: `_emerge/actions.py` `expand_set_arguments` (`unmerge_actions = ("unmerge", "prune", "clean", "depclean", "rage-clean")`) checks `sets[s].supportsOperation("unmerge")` and sets `retval = 1`, which `run_action` returns immediately (`if retval != os.EX_OK: return retval`), so nothing is removed even when valid package atoms sit beside the refused set, and the depclean-safety `ewarn` in `action_unmerge` never prints. Refusal does not depend on the set being non-empty (`set_atoms` non-empty check comes after).
- Which names: `@world` (`DummyPackageSet`), `@selected` (`WorldSelectedSet`), `@selected-packages`/`@selected-sets` (not expanded by portuale's `-C`; currently fail in `resolve_custom_set`), `@system` (`PackagesSystemSet`), `@installed` (`EverythingSet`) and `@profile` (`ProfilePackageSet`) all carry `_operations = ["merge"]` (`portage/_sets/base.py` default, `profiles.py`, `ProfilePackageSet.py`, `dbapi.py`, `files.py`). Portuale's refusal list covers the five merge-only built-ins that `run_unmerge_pretend` expands (`world`, `selected`, `system`, `installed`, `profile`). `@preserved-rebuild` (`libs.py` `PreservedLibraryConsumerSet`, `["merge", "unmerge"]`) and `/etc/portage/sets/<name>` (`StaticFileSet`, `["merge", "unmerge"]`) keep working (`-C @myset` is the card's opposite). `security` and `rebuilt-binaries` also lack `unmerge` in Portage but portuale does not expand them as built-ins, so they keep their existing `set '<name>' not found` error.
- Known stale shared pin left untouched (outside lane W ownership, shared `CASES`): `pmtest/pytests-contract-suite/test_emerge_pretend_contract.py:2965-2969` pins `-pC @system` to exit 0 and is recorded in `corpus/contract.json.xz` (corpus drift is a review-only `CorpusDrift` warning unless `PORTUALE_CORPUS_STRICT=1`). Coordinator must update that row's expected exit to 1.

## fn run_unmerge_pretend
- Set expansion: Portage's `root_config.sets[s].getAtoms()` / `_iter_atoms_for_pkg`. `@world`/`@selected`/`@system`/`@installed` are the built-in sets; anything else `@name` is a custom set file (recursively expanded, cycle-guarded). Portage's `root_config.setconfig.active` exclusion.
- Header: Portage's `_unmerge_display` (`unmerge.py:195`) prints it only under `--pretend`/`--ask`, before the per-atom matching loop.
- Accumulators: Portage's own `pkgmap` entry with its `selected`/`protected`/`omitted` sets; Portage's `unordered` dedup.
- Removal: Portage's `unmerge()` (`unmerge.py:637-699`): once `_unmerge_display` returns EX_OK and we're not in `--pretend`, the packages are actually removed. The removal loop walks `pkgmap` in exactly the preview order.
- Portage's `root_config.setconfig.active` -- the sets the user passed as `-C` targets. Excluded from the "still listed in package sets" check (their members are being removed from the set anyway). The same target order is carried as `active_sets` into `execute_unmerge`, which removes those names from `world_sets` after the loop (backlog #1331, `g18_sel` `unmerge-set`).
- Wildcard target: when a non-set target contains `*` and is not a valid package atom (`is_valid_package_atom`), Portage's `action_uninstall` wildcard branch runs before `unmerge` (backlog #1340, `g18_sel` `wildcard-and-bare`): `expand_wildcard_target` parses it with `allow_wildcard`, filters installed packages through `match_from_list`, and emits `cat/pkg` (or `=cat/pkg-version` for `=*`) atoms, adding `:slot`/`::repo` and re-matching the recorded metadata when present.

## fn run_unmerge_pretend (sys-apps/portage self-protection, #1412)
- Backlog #1412 (2026-12-26): the `sys-apps/portage` self-protection runs only when `root == "/"`. Portage grounds this in `_emerge/unmerge.py` `_unmerge_display` (`unmerge.py:368`: `unmerge_action != "clean" and root_config.root == "/"`). In a foreign ROOT the package is an ordinary candidate: `--depclean` selects, counts and removes it (`g25_depclean` run 3), and `--unmerge --pretend sys-apps/portage` selects it (run 8) instead of refusing. `--clean` never self-skips (already so).

## fn select_unmerge_targets
- The one package `unmerge` always refuses: Portage's `PORTAGE_PACKAGE_ATOM`.
- Bare name: Portage's `vartree.dep_match` "null category" lookup; ambiguous is Portage's `AmbiguousPackageName`.
- Omitted: Portage's `vartree.dep_match(cp)` minus selected/protected.

## fn expand_wildcard_target
- Portage `_emerge/actions.py` `action_uninstall`'s `elif "*" in x` branch (`actions.py:2874-2910`): `Atom(x, allow_repo=True, allow_wildcard=True)`, reject with `!!! '<x>' is not a valid package atom.` / `Please check ebuild(5) for full details.` on `InvalidAtom`, then for each `vardb.cpv_all()` that matches via `match_from_list` build `cpv_getkey(cpv)` (`=` + version for the `=*` operator), append `:slot`/`::repo` when the wildcard atom carries them, and when slot or repo metadata is needed re-match against the installed metadata (`_pkg_str(cpv, repo)`), skipping candidates that fail. Portuale uses `all_installed_packages`, `installed_pkg_repo`, and `InstalledPackage::match_str`.

## fn unmerge_display_header_text (#521)
- `_unmerge_display`'s two opening lines, as text so the unit test can pin them: for a non-`/` ROOT, `newline + ">>> Using system located in ROOT tree <ROOT>/"` (Portage's `settings["ROOT"]` already carries the trailing slash); under `--pretend`/`--ask`, `newline + ">>> These are the packages that would be unmerged:"`. `newline` is `"\n"` unless `--quiet`, hence the leading blank line on both. Shared by `-C`, `--clean`/`--rage-clean`, `--prune` and `--depclean`; `print_unmerge_display_header` is the printing wrapper. The legend block closes with a blank line (`unmerge.py:563-569` prints `...will not be removed.\n\n`).
- Backlog #566: the header renders through the shared `emerge_build::root_with_trailing_slash` now (byte-identical output for slash-less roots; a root that already ends in `/` no longer doubles it, matching Portage's normalised form). Behaviour-preserving by construction; the existing `ROOT tree /tmp/some-root/` pins stayed green untouched.
## fn print_unmerge_selection
- System warning: Portage's `_unmerge_display` `if not (protected or omitted) and cp in syslist`, to stderr (Portage's `writemsg_level(..., level=logging.WARNING)`).
- `syslist = root_config.sets["system"].getAtoms()`.
- The "still listed in the following package sets" warning: a `selected` package that a user-editable set (reached via `world_sets`) still lists would be re-pulled on the next `@world` update, so it's flagged. Portage's `unmerge.py:421-441` suppresses the flag for a set when an installed *higher-versioned* instance of the same cp *in a different slot* also matches the set atom (`pkg.slot_atom != inst_pkg.slot_atom` after the `pkg >= inst_pkg` break -> "a newer version, other slot") -- removing this version leaves the set satisfied by that one.

## fn feature_enabled
- Ports Portage's `"unmerge-backup" in self.settings.features` -- not a `make.globals` default token, so absent unless `FEATURES` names it. The two `execute_unmerge` reads (`unmerge-backup`, `split-elog`) predate its resolved `config` param (backlog #196 fix round 1) and keep the old fallback. Every build/merge path reads the resolved list instead: `config_features_list`/`config_features_string`, `MergeOptions::set_resolved_features`, and `ebuild_phases::features_string`/`emerge_build::resolved_features`.
- This is the **raw process-env fallback**, for the CLI boundaries with no resolved config (`ebuild <file>`) and for the two `execute_unmerge` reads (`unmerge-backup`, `split-elog`) that predate its resolved `config` param (backlog #196 fix round 1) and keep the old fallback. Every build/merge path reads the resolved list instead: `config_features_list`/`config_features_string` here, `MergeOptions::set_resolved_features`, and `ebuild_phases::features_string`/`emerge_build::resolved_features`.

## struct ExecuteUnmergeArgs
- `clean_world` / `active_sets`: Portage `unmerge()`'s `clean_world` gate and `setconfig.active` list (`unmerge.py:600,656,717-726`). `clean_world` is `--deselect != n`; false skips both per-package world cleanup (serial and the parallel worker) and the active-set removal after the loop. `active_sets` carries the `@name` targets in argument order for `deselect_sets_from_world`.
- Portage 3.0.84 1075 fields: `jobs`/`load_average` come from `--jobs`/
  `--load-average` (threaded through `dispatch_queries` -> `dispatch_maintenance`
  -> `dispatch_removal`, and through the autoclean path), `ordered` is Portage's
  `unmerge(..., ordered=...)` flag (`-C`/`--rage-clean` true; depclean/prune
  `result.ordered`; clean/prune `--nodeps`/autoclean false), and `unmerge_deps`
  carries `DepcleanResult.unmerge_deps`. Parallel is chosen only when
  `removal_list.len() > 1`, `jobs > 1` and `(not ordered || unmerge_deps is
  Some)`, so `-C` stays serial.
- `quiet` / `noinfo`: Portage's `--quiet` (`noiselimit < 0`); `noinfo` is Portage's `"noinfo" not in settings.features` (`post_emerge.py:127`).
- `repos` / `config`: Backlog #196 fix round 1: Portage calls `post_emerge` after the uninstall actions (clean/depclean/prune/unmerge/rage-clean -- `actions.py:4164-4175`, except deselect/buildpkgonly/fetchonly/pretend), whose tail is the GLEP 42 count notice.
- `repos` + `config` feed the GLEP 42 count notice; the vdb-changed gate is structural (every caller only reaches here with a non-empty `removal_list` and `pretend == false`).

## fn execute_unmerge
- `PORTAGE_TMPDIR` for the removal phases comes from the resolved config, calling environment highest (backlog #1335, `g20_unmergetmp`): the calling env wins over `make.conf`, matching `portage_tmpdir_from_env_or_config` and the merge path.
- `FEATURES=unmerge-orphans` keeps what the resolved `CONFIG_PROTECT` protects (Portage's `dblink.isprotected`); #333.
- `FEATURES=unmerge-backup` -> a `quickpkg` of each package before it's removed (`dblink._pre_unmerge_backup`). Its `BINPKG_FORMAT` follows the same resolved chain as every other `PackageOptions` construction site (backlog #173: calling env over `make.conf`/profile/`make.globals`, Portage's `config` precedence) -- resolved here, since this path carries no graph entry. A failed resolution keeps the old env-only fallback inside `package_options_from_env`'s `None` arm. `resolved_features` stays `None` on purpose: the `FEATURES` tokens keep their raw process-env fallback (only the format joins the chain).
- Standalone `emerge -C`: no replacing package, so neither feed (backlog #224). The entry is deleted at once, as before (S4.1 defers only the replace loop's deletes).
- Failure notice: backlog #196 fix round 1 -- Portage's `post_emerge` prints the notice regardless of retval, gated on the vdb having changed (`:112-117` early return). Same arm for the deselect-failure and info-regen-failure paths.
- Elog: Portage's `dblink.unmerge()` -> `self._elog_process(phasefilter=("prerm", "postrm"))`. `${T}` for a removal is `unmerge_one_installed`'s own `run_phase_from_saved_env` builddir (`<PORTAGE_TMPDIR>/portage/._unmerge_/<cat>/<pf>/temp`, backlog #1360), which only ever holds prerm/postrm logs here.
- Info/preserved/news tail: Portage's `post_emerge()` after `emerge -C` / `--depclean` / `--prune`; the GLEP 42 tail is `post_emerge.py:155` after the uninstall actions (`actions.py:4164-4175` -- clean/depclean/prune/unmerge/rage-clean; NOT deselect -- `run_deselect` never reaches here -- and never under `--pretend`). The vdb-changed gate is structural (`:112-117` early return).
- Elog: Portage's `dblink.unmerge()` -> `self._elog_process(phasefilter=("prerm", "postrm"))`: hand each removed package's `pkg_prerm`/`pkg_postrm` `elog`/`ewarn`/`eerror` output to the `echo`/`save`/`save_summary` modules. Backlog #1150: the `cpv_slot`s are read from the vdb before any removal deletes the entries, and `process_batch` receives `ElogTarget`s; the echo queue is flushed before the post-removal info update, after the removal loop (#1390).
- Backlog #1391: this path's `prerm`/`postrm` hooks now tee through the foreground `${T}/build.log` and carry the vdb `PORTAGE_REPO_NAME` via `run_vdb_saved_env_phase` (see `after_install.md`), so a failing hook reports the repo and log line instead of `cat/pkg-1:: failed` with no log line.

## fn deselect_from_world
- Ports Portage's `WorldSelectedPackagesSet.cleanPackage` (`_sets/files.py:336`), called by Portage's `unmerge()` right after each package is removed. The file rewrite matches Portage and `update_world_file` (Portage's `.write`). A world file that ends up empty is written empty (Portage's `replace([])`).
- Parallel unmerge workers call it from several threads, so the read-modify-write runs under `root_unmerge_lock(root)`; Portage does the same under `sets["selected"].lock()`. Without it two removals can read the same file and one is lost.
- Skipped when `clean_world` is false (`--deselect=n`), matching `clean_selected` (`unmerge.py:656-665`).

## fn deselect_sets_from_world
- Ports Portage's post-loop `for s in root_config.setconfig.active: sets["selected"].remove(SETPREFIX + s)` (`unmerge.py:718-726`; `EditablePackageSet.remove` discards the atom from `_nonatoms` and `WorldSelectedSetsSet.write` rewrites sorted). Removes only the `@name` entries actually targeted by this removal from `world_sets`, leaves the world file and unrelated sets alone, runs under `root_unmerge_lock`, and is skipped with `clean_world` false. No output; a no-match leaves the file untouched. Backlog #1331 (`g18_sel` `unmerge-set`).

## fn parallel_failure_report
- Builds the `!!! unmerge FAILURE` / `!!! Log file` / `!!! Not unmerged:` text and the exit code (the first failure's own `returncode`, as `failures[0][1]`) so the failure path is testable.

## fn print_unmerge_row
- Ports Portage's `_unmerge_display` per-package rows: `(mytype + ": ").rjust(14)`; each `selected` version is `colorize("UNMERGE_WARN", v + " ")` (red), each `protected`/`omitted` version `colorize("GOOD", v + " ")` (green) -- the label and `none` stay plain. Reproduced faithfully, trailing spaces and all.
- One `    selected: 1.0 ` / `   protected: none ` / `     omitted: ...` row of `_unmerge_display`'s per-package block: the label right-justified into 14 columns (`(mytype + ": ").rjust(14)`), then each version followed by a trailing space, or the literal `none ` when empty -- reproduced faithfully, trailing spaces and all. The label and `none` stay plain.

## fn installed_cp_versions
- Ports Portage's `vartree.dbapi.cpv_all()` split out. The backend's listing (`files`: the same walk, each category and entry directory tested with `is_dir`; `-MERGING-<pf>` entries skipped). #116: through the vdb seam; the main slot only (an absent `SLOT` is `""`, like the old `unwrap_or_default`).

## fn resolve_cleanup_args
- Ports Portage's `action_depclean` argument handling (`actions.py:848-863`): ambiguous bare name -> `!!! ... ambiguous` + `Err(1)`; one matching nothing prints to stderr; `null/` prefix stripped for display.
- Shared by `--depclean` and `--prune`: resolve each bare name against the vdb null-category scan (ambiguous -> `!!! ... ambiguous` + `Err(1)`), then check every resulting atom -- one matching nothing prints `--- Couldn't find 'X' to <action>.` (stderr), and if *none* match, print `>>> No packages selected for removal by <action>` and return `Err(1)`. An empty `targets` is `Ok(vec![])` (the full, no-args form).

## fn run_parallel_unmerge (1075)
- Parallel path for `--jobs`: builds cpvs in removal order, applies
  `symlink_deps`, constructs `UnmergeScheduler`, holds `fs_lock_group(root)`
  across the run, and gives each package a per-package `MergeOptions` clone
  with `log_file = build_log_path(...)` (so hook output and the failure message
  land in the reported log). Each worker takes `merge_critical_section()` around
  `unmerge_one_installed` and, when `clean_world`, `deselect_from_world` after
  success. Failure reporting matches `_unmerge_parallel`: `!!! unmerge FAILURE: cpv`, optional
  `!!! Log file: 'path'` when it exists, `!!! Not unmerged: ...`, first failure
  return code (1) as exit; no further tasks start after a failure.
- `_symlink_deps` is applied inside `run_parallel_unmerge` before the scheduler
  is built, matching `unmerge.py::_unmerge_parallel`'s call shape.

## fn execute_unmerge (autoclean flag)
- Backlog #404 (02.346 S11): `autoclean: bool` skips the post-removal info-dir regen, the preserved-libs notice and the GLEP 42 notice, which the merge's own `show_post_merge_notices` runs right after the auto-clean (Portage runs all three in `post_emerge`, after the auto-clean unmerge returns). The elog batch, the world cleanup and the removal loop itself are unchanged; manual paths pass `false`.

## fn execute_unmerge (signal guard)
- `ExitOnSignalGuard::install` covers the whole run. Every removal driver reaches this one function -- `-C` and `--rage-clean` through `run_unmerge_pretend` (`standalone_actions.rs`), `--depclean` likewise, `--prune`/`--clean` and the post-merge auto-clean through `run_prune_nodeps_or_clean` -- so one install at the top protects them all; before this none installed a guard, and `SIGINT` took the default disposition and killed the process mid-removal.
- `merge_critical_section()` is taken inside the loop, immediately before `unmerge_one_installed`, and dropped after it returns. `unmerge_one_installed` runs `pkg_prerm` -> file removal -> `pkg_postrm` -> VDB retire (`vartree.py:2447` `dblink.unmerge` removes the files at `:2644` and runs postrm at `:2674`; `unmerge` at `:6470-6474` deletes the entry after it), so one section spans the whole package and a signal cannot leave a VDB entry whose files are gone.
- The section is around each call rather than inside `unmerge_one_installed`: the replace loop calls that function while the merge's own section is open, and opening a second section there would make every replaced-version removal nest. Keeping it in this loop also means one section per package, and a signal between two packages wins the gate, so the next package's section never opens and nothing of it is touched.

## `-C`/`--rage-clean` stderr and no-atom text (#553)
- The depclean-safety note (` * This action can remove important packages!...`, Portage's `textwrap.wrap(msg, 72)` rendering hardcoded -- deterministic) prints on stderr for every `-C` run when not `--quiet` (`--quiet-unmerge-warn` is not a parsed flag). `--- Couldn't find '...' to unmerge.` moved stdout -> stderr with Portage's leading blank line (`writemsg noiselevel=-1`).
- Empty targets for `unmerge`/`rage-clean`: `\nemerge {action} can only be used with specific package names\n\n` on stdout, rc 1. `--clean`/`--prune`/`--depclean` keep the old `emerge: no package atoms...` error (a bare `--clean` cleans globally in Portage -- different path, out of scope).

## `safety_note` gate + WARN-colored ` * ` span (#553 follow-ups)
- The note and the no-atoms usage are gated on a `safety_note: bool` set
  only at the two standalone call sites (`-C`, `--rage-clean`): the
  depclean/prune/clean display reuse passes `action: "unmerge"` for wording
  and must stay silent (caught by the suite: the first cut leaked the note
  into `--depclean` stderr).
- The ` * ` span is `color.c("WARN", " * ")` (yellow under `--color=y`,
  plain otherwise), matching `EOutput.ewarn` byte-for-byte on host
  (`--pretend -C --color=y` oracle).
