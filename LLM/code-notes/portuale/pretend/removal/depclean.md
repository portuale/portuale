# crates/portuale/src/pretend/removal/depclean.rs
`--depclean`.

## struct LibConsumerProtection
- One cleanlist package `--depclean-lib-check` keeps installed: it solely provides a library still needed at link level (`NEEDED.ELF.2` soname) by a package that is *not* itself being removed. Surviving consumer cpv -> the sonames it needs, sorted (Portage's `sorted(libs)` / `sorted(consumer.mycpv ...)`).

## fn lib_consumer_scan
- Ports Portage's `_calc_depclean` `--depclean-lib-check` scan (`actions.py:1381-1546`), narrowed to its pure computation. For every cleanlist package, takes the `NEEDED.ELF.2`-indexed objects it owns that carry a `DT_SONAME`, and asks `needed_elf::find_consumers` (non-greedy, so a consumer already satisfied by *another* provider of the same soname is excluded -- Portage's `actions.py:1454-1504` multi-provider filter) which surviving objects still link against them. A consumer whose owning package is itself in the cleanlist is dropped (Portage's `lib_consumer in clean_set`).
- **Documented narrowing**: Portage's multi-provider filter only lets an *alternative* provider satisfy a consumer when that alternative's own package is not also being removed; `find_consumers` is not clean-set aware, so portuale can under-report in the (rare) case where the only surviving provider of a soname is itself another cleanlist member. Also Portage's intermediate `>>> Assigning files to packages...` progress line can appear with no WARNING following (all consumers satisfied elsewhere); portuale prints it only alongside the WARNING.
- The objects this package owns that provide a soname: Portage's `pkg_dblink.getcontents()` intersected with the linkmap, non-empty soname. Final sort: Portage's `sorted(consumer_map, key=cmp_sort_key(cmp_pkg_cpv))`.

## fn apply_depclean_lib_check
- Ports Portage's `_calc_depclean` `--depclean-lib-check` phase (`actions.py:1356-1590`): run `lib_consumer_scan` on the tentative `result`, print the `>>> Checking for lib consumers...` progress and, when any provider must be kept, the `* ...one or more packages will not be removed` WARNING (Portage's `bad(" * ")` prefix, `logging.WARNING` -> stderr) plus the per-provider `pulled in by:` / `needs <soname>` detail, then hands the protected providers to `recompute` (a second `depclean_cleanlist` / `prune_cleanlist` pass that seeds them as roots so their own deps also leave the cleanlist). A no-op when `lib_check` is off (`--depclean-lib-check=n`) or the cleanlist is already empty.
- Warning shape: Portage's `"".join(bad(" * ") + f"{line}\n" for line in textwrap.wrap(msg, 70))` -- the wrap is pinned here since it never changes. Second `msg` list: a blank ` * ` line, then `  <cpv> pulled in by:` and `    <consumer> needs <sonames>` per provider, then a trailing blank ` * ` line.
- Advisory-line encoding: `None` = Portage's leading bare `writemsg_stdout("\n")`; `Some("")` = Portage's `msg.append("\n")` (still `WARN(" * ")`-prefixed); `Some(text)` = a ` * `-prefixed advisory line. The first paragraph (`Depclean may break link level dependencies...`) is printed only when `--depclean-lib-check=n`.

## fn print_cleanlist_blocks (#523)
- `create_cleanlist`'s reverse-dependency blocks (`show_parents` under `--verbose`, then the per-package `show_cycle_suggestion`), extracted so both passes share them: Portage calls `create_cleanlist()` once before the `--depclean-lib-check` scan and again after the re-closure (`actions.py:1640`, `:1874`), so the blocks legitimately print twice when the lib check fires. The second pass is preceded by another `Calculating dependencies ... done!` (`:1859-1862`).

## fn apply_depclean_lib_check (return value, #523)
- Returns `(result, recomputed)`; `recomputed` drives the second notice + block printing in `run_depclean_pretend` and `run_pretend`'s prune half. Its three progress lines (`>>> Checking for lib consumers...`, `>>> Assigning files to packages...`, `>>> Adding lib providers to graph...`) are Portage INFO-level `writemsg_level`, i.e. **stdout**; only the "In order to avoid breakage" warning block is WARNING-level (stderr).

## fn depclean_unresolved_halt
- Ports Portage's `_calc_depclean` `unresolved_deps()` halt (`actions.py:1177-1248`): depclean/prune print the `bad(" * ")`-prefixed `Dependencies could not be completely resolved ...` block (`logging.ERROR` -> stderr) and exit 1 without removing anything. `is_prune` adds the prune-only `use --nodeps` trailer. Wrap: Portage's `textwrap.wrap(..., 65)` -- pinned, it never changes.

## fn halting_unresolved
- Portage sets `allow_missing_deps` whenever arguments are given. That would remove a package from under a stale record naming it, so an unmet atom naming a package in the cleanlist still stops the run.

## struct RunDepcleanPretendArgs
- `repos`: threaded into the post-removal GLEP 42 count notice (backlog #196 fix round 1).
- `deselect`: Portage's `action_depclean` `deselect = myopts.get("--deselect") != "n"`. See `depclean_cleanlist`'s `deselect` param.
- `pretend`: Portage's `action_depclean:908-911` (`Number removed:` vs `Number to remove:`).
- `quiet` / `noinfo`: threaded into the post-removal info-regen block (Portage's `--quiet` suppression + resolved-config `noinfo`).

## fn depclean_empty_world_halt (#1320)
- Backlog #1320 (2026-12-26): halts when `@selected` (`world_atom_count` from `world_seeds`: world file plus `world_sets` expansions), `@system` (`config.system_packages`) and `@profile` (`config.profile_packages`) are all empty. Called after `world_seeds` is built and before `depclean_cleanlist`, so no cleanlist is computed and nothing is removed; exits 1 before the removal preview and before the stats block.
- Portage grounding: `_emerge/actions.py` `_calc_depclean` (`actions.py:1229-1263`): warns `!!! You have no system list.` when `not (system or profile)`, warns `!!! You have no world file.` when `not selected`, and sets `set_error = True` with `!!! Your @world set is empty.` only when `getSetAtoms("world")` is empty, then prints `!!! Aborting due to set configuration errors displayed above.` and returns `_depclean_result(1, [], ...)` (`action_depclean` returns `rval` before `unmerge` and before the stats block). In `cnf/sets/portage.conf` `[world]` is `DummyPackageSet` with `packages = @profile @selected @system`, and `getSetAtoms` recurses into `@`-named nonatoms (`portage/_sets/__init__.py:314-338`), so `world_atoms` is empty iff all three of `profile`, `system`, `selected` are empty. Whenever `@world` is empty all three diagnostics' conditions hold together, so all four lines always print together. With `--depclean <atoms>` Portage runs the same check (`_calc_depclean` checks `set_error` before using `args_set`), and `--deselect=n` does not change `world_atoms`.
- Scope: only the empty-`@world` abort is ported; Portage's standalone `You have no system list.` / `You have no world file.` warnings on non-aborting runs are not emitted, so normal depclean output on non-empty `@world` is byte-unchanged (card's opposite). `--prune` (`run_prune_pretend`) is left unchanged because #1320 names `--depclean` only.

## fn run_depclean_pretend
- Split (pure move) into `print_depclean_advisory` and `load_depclean_world_seeds`.
- Ports Portage's `emerge --pretend --depclean` / `-pc` (`action_depclean` + `_calc_depclean`, no package arguments). Portage's `action_depclean` literally feeds its cleanlist to `unmerge(..., "unmerge", cleanlist, ordered=ordered)` (and without `--pretend` that same `run_unmerge_pretend` really removes them via `execute_unmerge` + per-package `deselect_from_world`), after the safety halt and `--depclean-lib-check` have already run. See `portage_repo::depclean_cleanlist`'s doc comment for the graph and its documented narrowings.
- `emerge -pc <atoms>` (the `--depclean <atoms>` narrowing): the world "selected" plain atoms are dropped (the named packages get deselected *and* removed), every other installed package becomes a protected root, and the cleanlist is just the `args`-matched packages nothing else needs -- see `depclean_cleanlist`'s doc comment.
- Bare-name targets get their category from the vdb, then each atom is checked against the vdb (Portage's `action_depclean`, `:848-863`).
- Advisory block: Portage's `action_depclean` shows it only with no package arguments (`not myfiles`), non-quiet. The "Depclean may break link level dependencies" first paragraph is Portage's own `if "preserve-libs" not in features and --depclean-lib-check == "n"`. Each line is `colorize("WARN", " * ")` (yellow) + text, and each backtick-wrapped command inside the text is `good("...")` (green). `None` = Portage's leading bare `writemsg_stdout("\n")`; `Some("")` = Portage's `msg.append("\n")` (still `WARN(" * ")`-prefixed).
- `@world` = the `world` file (parent `@selected`, Portage's `show_parents`) plus each `world_sets` nested set's own atoms (parent `@<name>`). `depclean_cleanlist` drops these seeds in `args` mode.
- Safety halt: Portage's `_calc_depclean` `unresolved_deps()` (`actions.py:1247`).
- Verbose reverse-deps: Portage's `create_cleanlist` `elif "--verbose": show_parents(pkg)`.
- Removal-order line: Portage's `_calc_depclean` prints it only when there's something to remove.
- Stats block: Portage's `action_depclean` prints it after `unmerge()` returns. A mid-removal failure Portage-`sys.exit`s before this.
- Removal-order line: Portage's `_calc_depclean` prints `>>> Calculating removal order...` only when there's something to remove; then `unmerge(..., "unmerge", cleanlist)` renders the per-package block.
- Portage's `action_depclean` calls `unmerge(root_config, myopts, "unmerge", cleanlist, ordered=ordered)` -- the same `unmerge()` the `-C` path uses. Without `--pretend`, `run_unmerge_pretend` removes them.

## fn run_depclean_pretend (#1412, #1428)
- Backlog #1412 (2026-12-26): the stats count excludes a cleanlist `sys-apps/portage` when `root == "/"`, because `run_unmerge_pretend` moves it to `protected` and removes nothing for it; in a foreign ROOT it is an ordinary selected package (`g25_depclean` run 3: all four selected, `Number to remove: 4`). Portage's `action_depclean` prints `len(cleanlist)` and so counts the protected package on `ROOT=/`; that bug is not copied.
- Backlog #1428 (2026-12-26): a declined `--ask` prompt returns 130 from `run_unmerge_pretend`, and the stats label becomes `Number to remove:` (Portage's `unmerge()` sets `myopts["--pretend"] = True` on a No answer, and `action_depclean` checks `--pretend`), matching `g25_ask` run 12. A confirmed ask still prints `Number removed:`.

## fn print_cycle_suggestion
- Text of Portage's `show_cycle_suggestion` (`_emerge/actions.py`, `96c320967`, bug 346351, backlog #508). Printed after the package's own `pulled in by` block (`--verbose`), in the kept order, the same order Portage uses (`sorted(vardb, cmp_pkg_cpv)`; portuale keeps its existing version-aware order for the reverse-dependency blocks, so a cpv sort can differ only for versions that compare differently as strings).
- Oracle `LLM/evidence/2026-10-23-508/` (13 shapes, `compare.sh`): stdout lines match, rc matches.

## fn run_depclean_pretend (#508)
- Empty cleanlist with package arguments and without `--pretend`: Portage `_calc_depclean` ends with `if args_set and "--pretend" not in myopts: return _depclean_result(1, ...)` and `action_depclean` returns before the summary, so the run prints the nothing-selected lines and exits 1 with no `Packages installed:` block. Portuale now does the same (before, it printed the summary and exited 0). Oracle `11-pair-a-no-pretend` (rc 1 on both managers).

## fn run_depclean_pretend resolution notice (#522)
- `_complete_graph` runs behind the resolver's notice: Portage prints `Calculating dependencies ... done!` on stdout (the spinner's static form when piped), preceded by its blank line and with no timing line (depclean never calls `_show_resolution_report`). Portage: `_emerge/actions.py`, `_calc_depclean`; `stdout_spinner.end_notice`.
