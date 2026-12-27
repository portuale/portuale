# crates/portuale/src/pretend/args.rs
Parsing `emerge` arguments into `EmergeOpts`. Context moved out of the code comments (#336 Phase 7); the code keeps only the short why.

## struct EmergeOpts
- The options `run` reads, parsed from argv (`EMERGE_DEFAULT_OPTS` first, so argv wins for last-wins options).
- `jobs_given` (#1433): set by every `--jobs`/`-j` spelling; `--resume` uses it to tell an explicit `--jobs=1` (overrides a saved `--jobs`) from the untouched default `jobs: 1` (keeps the saved value), matching Portage `actions.py`'s `resume_opts.update(myopts)`. The golden table now renders the extra `jobs_given: false`/`true` field.

## fn parse_emerge_args
- Parses argv into `EmergeOpts` (which `Default`s to "no option given") by tokenising with `portage_emerge_args::parse` and applying each `Token` in argv order to the `apply_*_opts` family below via a short-circuit `||` chain, so arm shadowing is unchanged.
- On a tokenizer `ParseError`, the words before the failing index are tokenised and applied first, so an apply-time error on an earlier word still wins (the tokenizer validates only shapes; `--deep=bogus` is still the `Invalid --deep parameter` line, not a later unknown word).
- `Unknown` reports through `report_option` with the tokenizer's `shown`; `MissingValue` through the per-option text in `missing_value`; `InvalidChoice` through `invalid_choice` with the option's choice list.
- `Err` carries the exit code of an option error, already reported.
- Long-option spelling follows the shared tokeniser: an exact row or a unique long-name prefix (argparse abbreviation, #1406) resolves to that option, while an ambiguous prefix stays unknown. `EMERGE_DEFAULT_OPTS` is prepended to argv and goes through this same parser, so optional values and abbreviations behave the same there (#1404).

## fn jobs_count
- Portage `main.py:1036-1039`: an explicit `--jobs=0` means the CPU count (not "one job"). Shared by every `--jobs` spelling below.

## fn apply_prompt_opts
- Portage `main.py:1352`: skip `EMERGE_DEFAULT_OPTS` entirely. The skip itself happens on the raw argv in `args_with_emerge_defaults`; accepted here as a no-op.
- Portage `true_y_or_n`: a bare flag (Portage `insert_optional_args` inserts `"True"`), `--ask=y` / `--ask=True` / `--ask=n`, or a separate `y` / `n` word (only `y`/`n` are consumed -- Portage's insert `y_or_n` set; a separate `True` stays a positional atom, same as here where it falls through to the atom args below).
- Portage `true_y_or_n`: a bare flag (Portage `insert_optional_args` inserts `"True"`), `--read-news=y` / `--read-news=True` / `--read-news=n`, or a separate `y` / `n` word -- same separate-word shape as `--ask` above.

## fn apply_mode_opts
- Owns the update-mode arms (`--newuse`, `--changed-use`, `--nodeps`, `--onlydeps`, `--onlydeps-with-rdeps/--onlydeps-with-ideps`, `--oneshot`), in source order; see `## flags: resolver inputs` for the with-rdeps/with-ideps grounding.

## fn apply_display_opts
- --columns: display-only, same "entirely independent of resolution" shape as --tree above (Portage output_helpers.py's own MergeListItem.conf.columns is a display-layer flag, never consulted anywhere in depgraph.py) -- mutually exclusive with --tree, checked once parsing finishes (see the "can't specify both" check below).
- --depclean-lib-check y|n: Portage `main.py:442` (`_DEPCLEAN_LIB_CHECK_ DEFAULT = True`). Only consulted by `--depclean`/`--prune`. `n` disables the `NEEDED.ELF.2` soname-consumer scan (and, no-args, adds the `Depclean may break link level dependencies` advisory paragraph).
- Portage `emerge --color y|n` (`main.py:421`): the explicit override that wins over `NO_COLOR`/`NOCOLOR`/isatty. A required value -- `y` or `n`, as `--color y` or `--color=y`.
- Portage `main.py`: `"choices": true_y_or_n` -- a value flag (`y`/`n`/`True`). Bare (no value) is lenient here -> `y`.

## fn apply_depth_opts
- Owns `--update`, `--noreplace`, `--deep`/`--deep=`, `--backtrack`/`--backtrack=`, in source order; the integer-peek grounding is `## value-shape conventions` (`--deep`/`--backtrack`/`--jobs` peeking).
- The shared tokenizer accepts a separate integer as `u64`, but `--deep`/`--backtrack` store a `u32`: an over-wide separate word keeps the bare meaning (`Unlimited`, or the default backtrack) and is pushed back as a positional atom. The `=` spellings never become positionals; they keep the `Invalid --deep/--backtrack parameter` error. `--deep -1` does not consume `-1` (not a `u64`), so the word is re-read as `--oneshot`, as before.

## fn apply_atom_list_opts
- Owns the repeatable atom-list arms (`--exclude`, `--reinstall-atoms`, `--useoldpkg-atoms`, `--rebuild-exclude`/`--rebuild-ignore`, each bare + `=`), in source order; the append grounding is `## value-shape conventions` (append flags).

## fn apply_rebuild_opts
- `--binpkg-changed-deps[=y|n]` (Portage `true_y_or_n`): `None` = auto (Portage `create_depgraph_params.py`'s "enabled unless `--usepkgonly`"), `Some(true|false)` = explicit force on/off. `--use-ebuild-visibility[=y|n]` (Portage `true_y_or_n`, default off).
- --dynamic-deps (Portage `y_or_n`; Portage default is "y" for a source install -- see create_depgraph_params.py). ON is portuale's own long-standing behaviour (an AlreadyInstalled package's `--deep` walk reads the current ebuild); only `=n` flips it to the vdb snapshot. `--nodeps` forces it off (Portage `create_depgraph_params.py:122`).
- --implicit-system-deps (Portage `y_or_n`, `main.py:490`, default "y"): whether `@system` members are assumed to be implicit dependencies. Only `=n` disables -- Portage `create_depgraph_params.py:120` (`myopts.get("--implicit-system-deps", "y") != "n"`), and for a `--pretend` merge list that only shows up in `_merge_order_bias` (depgraph.py:9279 early-returns): with `=n`, the @system-first / reference-count sort is skipped and the list stays in discovery order. Threaded into the resolver.
- Portage `true_y_or_n` (`main.py:390`/`709`) + `default_arg_opts` (bare -> `y`): same bare / `=y` / `y` / `=n` / `n` / `True` shape as the `--rebuild-if-*` block above. Both are resolver-time overrides of an automatic default -- applied via `portage_repo::set_binpkg_changed_deps_override` / `set_use_ebuild_visibility` (process-globals, the same env-free pattern `--useoldpkg-atoms` uses).

## fn apply_graph_opts
- --complete-graph (Portage `true_y_or_n`, `main.py:155`/`878-881`, OFF by default -- only a `y`-ish value turns it on). "completely account for all known dependencies": Portage `create_depgraph_params.py:169-175` sets `myparams["complete"]`, which `depgraph.py::_complete_graph` turns into a forced deep walk (see `resolve_pretend_graph`'s `complete` param). `--rebuild-if-{unbuilt,new-rev,new-ver}` imply it too (same `create_depgraph_params.py` block); `--nodeps` pops it.
- --solver=<portage|pubgrub>: portuale-only (Portage `emerge` has no `--solver`), same "special-cased, not in emerge_options.rs" treatment `--shell`/`--json` get. Picks the dependency-solving algorithm: the backtracking walk (default, the one Portage runs) or lu-zero's PubGrub bridge over the same repo facts (see `solver_bridge.rs`). (Until #755 a `resolvo` value drove lu-zero's resolvo bridge; the backend is deleted and the value is an ordinary unknown-value error.)
- Portage `true_y_or_n` -- bare / `=y` / `=True` -> on, `=n` -> off (Portage `main.py:878-881`: default `None`, only a `true_y` value flips it to `True`). Same bare/`=y`/`=n` shape as the `--rebuild-if-*` block above.

## fn apply_output_opts / verbose level
- Portage 3.0.84 counts repeated `--verbose`/`-v` options (`action: append`):
  each `-v` raises the level by one, `--verbose=n` resets it to zero, and the
  field is a `u32` (`0` is off, matching Portage's `None`). The shared
  `apply_verbose_value` also drives `command_line_verbose_level`, which counts
  the raw command-line argv without emitting parser diagnostics. A combined
  short bundle already emits one `Token::Opt` per letter in
  `portage-emerge-args`, so `-pvv` and `-vpv` reach this handler twice and
  keep both `-v` occurrences (`-pvv` is `--pretend` plus level 2).
- `verbose_level(combined, cmdline)` mirrors Portage `_emerge/main.py`:
  `EMERGE_DEFAULT_OPTS` and the command line each count their own level, and
  the mixed parse takes the higher rather than the sum (`-v` in both stays
  `-v`); a command-line `--verbose=n` still resets the mixed sequence. The
  emerge entry point applies it after the combined parse when the level is
  non-zero (Portage's `"--verbose" in opts`).

## fn apply_output_opts
- Portage `--quiet`/`-q`: `true_y_or_n` choices (`_emerge/main.py:612-614`, normalized `in true_y` at `:939-941`); a bare occurrence inserts `"True"` via `insert_optional_args` (`:172` is in the `y_or_n` insert set, so only a separate `y`/`n` is consumed and a separate `True` stays positional) -- the same optional-value shape `--verbose`/`-v` has. Sets Portage `_DisplayConfig` verbosity to 1 (see `render` / `use_suffix` / `attr_display_field` for what that changes).
- Portage "--deselect": `true_y_or_n` choices (`_emerge/main.py:446-449`, normalized `in true_y` at `:869-870`), the same optional-value shape "--verbose"/"-v" already has -- a bare `--deselect`/`-W` inserts `"True"` via `insert_optional_args` (`:158` is in the `y_or_n` insert set, so only a separate `y`/`n` is consumed and a separate `True` stays positional; see that branch's own comment). Unlike "--verbose", a bare "--deselect"/"-W" turns this whole invocation into a different, standalone action (see run_deselect's own doc comment) rather than modifying the ordinary --pretend resolution -- Portage main.py's own "if myaction is None and myoptions.deselect is True: myaction = 'deselect'".

## fn apply_action_opts
- Portage "argument_options" with `"choices": ("y", "n")` -- unlike --exclude (arbitrary text) or --deep/--verbose (either an optional peek, or values beyond y/n), this is a REQUIRED, closed-choice value: a missing value is a Portage, immediate usage error (same shape as --exclude's own), and a value that's neither "y" nor "n" is *also* a Portage, immediate usage error (Portage argparse's own choices validation) -- there's no "not given at all" default to silently fall back to for either failure mode.
- Portage "--with-bdeps-auto": the identical required, closed-choice ("y"/"n") shape "--with-bdeps" itself has -- both live in Portage main.py's own "argument_options" table, registered the same way, not the optional-value "y_or_n" shape --changed-slot/--with-test-deps have.

## fn apply_toggle_opts
- `None` until an explicit `--selective`/`--selective=y`/`--selective=n` is given, so `n` can override whatever `update`/`newuse`/ `changed_use`/`changed_deps`/`changed_slot`/`noreplace` computed -- matching Portage `create_depgraph_params.py`'s own unconditional `if myopts.get("--selective") == "n": myparams.pop("selective", None)`, checked after every other trigger. See `selective`'s own computation just before the `resolve_pretend_graph` call below.
- Portage "--changed-deps-report": `true_y_or_n` choices (`_emerge/main.py:409-411`, normalized `in true_y` at `:854-857`), the identical optional-value shape "--changed-deps" already has -- a bare occurrence inserts `"True"` via `insert_optional_args` (`:154` is in the `y_or_n` insert set, so only a separate `y`/`n` is consumed). No short alias (Portage main.py declares none). Unlike --changed-deps, this never changes what gets reinstalled -- see resolve_pretend_graph's own doc comment.
- Portage "--changed-slot": `true_y_or_n` choices (`_emerge/main.py:413-415`, normalized `in true_y` at `:860-863`), the identical optional-value shape "--changed-deps" already has -- a bare occurrence inserts `"True"` via `insert_optional_args` (`:153` is in the `y_or_n` insert set, so only a separate `y`/`n` is consumed). No short alias (Portage main.py declares none).

## fn apply_build_opts
- Owns `--changed-slot`, `--newrepo`, `--noconfmem`, `--emptytree`, `--buildpkgonly`, `--buildpkg`, `--quiet-build`, `--keep-going`, `--debug`, `--resume`, in source order; the optional-value grounding is `## value-shape conventions`.
- `--noconfmem` (Portage boolean option, `main.py:18`): sets `EmergeOpts::noconfmem`, later ORed into `MergeOptions::noconfmem` so a remembered `._cfgNNNN_` update is offered again (#1349).

## fn apply_query_opts
- --fuzzy-search (Portage `true_y_or_n`): `emerge --search`'s own `difflib.SequenceMatcher` fuzzy matching. Portage `action_search`: `fuzzy = myopts.get("--fuzzy-search") != "n"` -- ON by default, only `--fuzzy-search=n` disables it.
- --regex-search-auto (Portage `y_or_n`, `"default": "y"`): auto-detect a regular-expression search key. Portage `action_search`: `regex_auto = myopts.get("--regex-search-auto") != "n"`.
- --search-similarity (Portage: a float 0..100, default 80): the minimum `SequenceMatcher.ratio()` percentage a fuzzy hit needs. Portage `search.py`: `self.search_similarity = 80 if search_similarity is None else search_similarity`.
- --regen (Portage `action_regen`): regenerate every repo's `metadata/md5-cache` by running each ebuild's `depend` phase. A Portage write action -- rejects `--pretend`. --metadata (Portage `action_metadata`) transfers a repo's pre-generated cache into portage's own `depcachedir`; portuale reads `metadata/md5-cache` directly and has no `depcachedir`, so the transfer is a no-op. --sync is a permanent non-goal -- `emerge --sync` prints "Functionality has moved to `emaint sync`." and exits 1.

## fn apply_jobs_opts
- `--jobs`: a separate word may be an integer or `y`/`n` (Portage `insert_optional_args`'s `valid_integers_or_y_or_n`, #1404/#1405); `y`/`True` means unlimited like a bare `--jobs`/`-j`, `n` means the default serial count (1). A separate word the shared tokenizer accepts as `u64` is stored through `usize`: on a 64-bit target the ranges match, but a failed `usize` parse still falls back to bare `usize::MAX` and pushes the word back as a positional atom, like the old peeker. The `=` spelling keeps the `Invalid --jobs parameter` error for other values.
- All `--jobs` spellings set `opts.jobs_given = true` (the short `-j` maps to the same long name), for `--resume`'s CLI-over-saved override (#1433).
- --jobs[=N] / -j[N] (Portage `main.py`, `valid_integers`): the maximum number of concurrent jobs -- package *builds* for a plain source `emerge <atom>` (Portage `_emerge/Scheduler.py`'s `_max_jobs`), `depend` phases for `emerge --regen` (Portage `MetadataRegen`'s `max_jobs` -- see `regen.rs`). Default 1 = portuale's long-standing strictly-serial build+merge loop; a bare `--jobs`/`-j` means "as many as the work allows" (`usize::MAX`, capped by the scheduler); an explicit `0` means the CPU count (Portage `main.py:1036-1039`). The vdb merge step is always serialized regardless -- only the `install` phase runs in parallel, matching Portage. Only consulted for a plain source `emerge <atom>` and `--regen`; `--buildpkgonly` and the binary-merge paths stay serial (nothing to build in parallel).
- --root-deps: Portage main.py's own `choices: ("True", "rdeps")`, plus a bare form (no `=value` at all); `insert_optional_args` consumes a separate `rdeps` word, not `y`/`n` (#1404). Portuale doesn't distinguish "True" (fold DEPEND/BDEPEND/IDEPEND into RDEPEND) from "rdeps" -- and for this EAPI-7+-only fork it never needs to: at EAPI 7+ (`eapi_attrs.bdepend`, `depgraph.py:4218-4238`) the `--root-deps == "rdeps"` `ignore_depend_deps` branch is inside `else: if eapi_attrs.bdepend`, so `=rdeps` is a **complete no-op**. Every accepted form just enables the one behavior portuale implements: Portage running-root satisfiability for DEPEND/BDEPEND/IDEPEND atoms (which at EAPI 7+ genuinely target `/` for BDEPEND/IDEPEND and `ESYSROOT` ≈ ROOT for DEPEND). See `root_deps_satisfied_atoms`'s own doc comment.
- argparse's attached short-option form (`-j4`).
- Portage "--with-test-deps": `true_y_or_n` choices (`_emerge/main.py:745-747`, normalized `in true_y` at `:1133-1136`), the identical optional-value shape "--changed-deps"/"--changed-slot" already have -- a bare occurrence inserts `"True"` via `insert_optional_args` (`:191` is in the `y_or_n` insert set, so only a separate `y`/`n` is consumed). No short alias (Portage main.py declares none).

## fn apply_autounmask_opts
- --autounmask-continue (Portage `true_y_or_n`, `main.py:345`/`810`) and --autounmask-backtrack (Portage `choices: ("y", "n")`, a REQUIRED value, `main.py:338`, **disabled by default** -- `man emerge`). `--autounmask-continue`'s "write the changes and keep merging" path is gated on `"--pretend" not in myopts` (`depgraph.py:5796`), so under `--pretend` its only observable is the `actions.py:3772` warning against `--autounmask=n` -- but it also *implies* `--autounmask-backtrack=y` (`man emerge`), and that half IS observable here: it gates the `'backtrack` loop's autounmask re-drive (`Config::autounmask_backtrack`). `None` = flag not given.
- Portage "--autounmask-keep-keywords": `true_y_or_n` choices (`_emerge/main.py:365-367`, normalized `in true_y` at `:821-822`) -- a bare occurrence inserts `"True"` via `insert_optional_args` (`:146` is in the `y_or_n` insert set, so only a separate `y`/`n` is consumed and a separate `True` stays positional), the same optional-value shape "--changed-deps" already has.

## fn apply_autounmask_scope_opts
- Portage "--autounmask-keep-masks": `true_y_or_n` choices (`_emerge/main.py:369-371`, normalized `in true_y` at `:824-825`) -- a bare occurrence inserts `"True"` via `insert_optional_args` (`:147` is in the `y_or_n` insert set, so only a separate `y`/`n` is consumed and a separate `True` stays positional), the same optional-value shape "--changed-deps" already has.

## fn apply_binpkg_opts
- Owns `--usepkg`, `--usepkgonly`, `--getbinpkg`, `--getbinpkgonly`, `--binpkg-respect-use`, `--rebuilt-binaries` (each bare + `=y`/`=n`), in source order; see `## flags: binary packages`.
- Given-ness (#361 S1): every `--usepkg`/`-k` spelling (bare, `=y`/`=n`, separate `y`/`n` word, bundled `-k`) sets `usepkg_given`, and every `--getbinpkg`/`-g` spelling sets `getbinpkg_given`, because Portage's `bdeps=auto` rule and its `FEATURES=getbinpkg` fold test key presence (`"--usepkg" not in myopts`, `opts.get("--getbinpkg") is not False`). `EMERGE_DEFAULT_OPTS` needs no separate handling: it prepends to argv and parses through this same function.

## fn apply_quickpkg_opts
- Owns `--rebuilt-binaries-timestamp`, `--quickpkg-direct`, `--quickpkg-direct-root` (each bare + `=`), in source order; see `## flags: binary packages`.

## fn apply_token
- A bundle's trailing optional-value letter may take the next word when its separate set accepts it and every letter of the bundle is optional-value (`-av n` -> `-a` true and `-v` to `n`, #1404); a bundle sharing a plain flag leaves the next word positional (`-pv n`), and earlier bundled letters stay bare. The standalone `-a`/`--ask` handler also accepts the optional `-a y` / `-a n`. The bundle expansion itself now lives in `portage-emerge-args`; each resulting `Opt` is applied here.

## value-shape conventions (Portage grounding for the whole parse loop)
- Optional-value flags (`--ask`, `--verbose`, `--changed-deps`, `--selective`, …): Portage's `true_y_or_n` choices -- a bare flag means true (Portage's `insert_optional_args` inserts `"True"`), a separate `y`/`n` word is consumed, and a separate `True` stays a positional atom (only `y`/`n` are in the insert `y_or_n` set). `=y`/`=True`/`=n` forms are argparse's own `=` handling. Per-flag insert-set membership this was verified against: `--ask`, `--read-news`, `--onlydeps-with-rdeps`/`--onlydeps-with-ideps`, `--verbose`/`-v`, `--quiet`/`-q`, `--deselect`/`-W` (`:158`), `--changed-deps` (`:152`), `--changed-deps-report` (`:154`), `--changed-slot` (`:153`), `--selective` (`:183`), `--with-test-deps` (`:191`), `--autounmask-keep-keywords` (`:146`), `--autounmask-keep-masks` (`:147`). Normalization is `in true_y` at the matching `main.py` site (`--verbose`, `--quiet` at `:939-941`; `--deselect` at `:869-870`; `--changed-deps` at `:848-851`; `--changed-deps-report` at `:854-857`; `--changed-slot` at `:860-863`; `--selective` at `:988-989`; `--with-test-deps` at `:1133-1136`; `--autounmask-keep-keywords` at `:821-822`; `--autounmask-keep-masks` at `:824-825`).
- `--deep`/`--backtrack`/`--jobs` peeking: Portage's `valid_integers` `__contains__`, checked by `insert_optional_args` before optparse ever sees the value. A bare flag, or one followed by anything non-numeric, means unlimited depth (`myoptions.deep == "True"` for `--deep`). The `=` forms are argparse's native mechanism instead, so a non-numeric value there is an immediate parse error (Portage's `parser.error("Invalid --deep parameter: ...")`).
- Append flags (`--exclude`, `--reinstall-atoms`, `--useoldpkg-atoms`, `--rebuild-exclude`/`--rebuild-ignore`, `--usepkg-exclude`/`--usepkg-include`, `--getbinpkg-exclude`/`--getbinpkg-include`, `--buildpkg-exclude`): Portage's `action: "append"` -- repeatable, each occurrence's own value itself a space-separated atom list (Portage `bin/emerge` help text: "A space separated list of package names or slot atoms"). A missing value is an immediate usage error.
- REQUIRED-value flags (`--with-bdeps`, `--autounmask-backtrack`, `--quickpkg-direct`, …): Portage's `argument_options` with `choices` -- a missing or out-of-choice value is an immediate usage error with no default to fall back to.
- Short-flag bundles (`-pv`): decomposed one character at a time, left to right. This differs from Portage `emerge`'s own recycling-based algorithm (same outcomes, different internal order). A trailing optional-value letter in a bundle consumes the next word when its separate set accepts it and the whole bundle is optional-value (`-av n`); a bundle sharing a plain flag leaves the next word positional (`-pv n`). `D` joins `j`/`l` as an attached first-letter value (`-D2`, #1406). The standalone `-a`/`--ask` handler still accepts `-a y` / `-a n`.

## flags: prompts and resume
- `--ask`/`-a`: after the merge/removal list, before anything executes, prompt `Would you like to ...? [Yes/No]` (Portage's `UserQuery.query`, `_emerge/actions.py:525` / `unmerge.py:621`). "No" prints `Quitting.` and exits 130, while EOF/SIGINT prints only `Interrupted.` and exits 130 (Portage exits from inside `query`, so its `Quitting.` never runs -- backlog #240). (`128 + SIGINT`.)
- `--read-news`: Portage's `y_or_n` insert default (`main.py:175`), `choices: true_y_or_n` (`main.py:625`), normalized to `True`/`None` at `main.py:950-953`. Offers `eselect news read` while calculating dependencies (Portage `actions.py:4266-4281`, backlog #231).
- `--resume`/`-r` + `--skipfirst`: Portage's `_emerge/Scheduler.py` resume handling -- `--resume` replays `mtimedb["resume"]["mergelist"]`; `--skipfirst` drops the first (failed) entry. Portuale writes that list when a source merge fails (see `mtimedb::write_resume_list`).

## flags: display-only
- `--tree`/`-t`, `--unordered-display`, `--columns`, `--alphabetical`: display-only, independent of resolution (Portage's `_tree_display` / `MergeListItem.conf.columns` / `conf.alphabetical` all live in `output_helpers.py`'s display layer, never `depgraph.py`'s core resolution). `--columns` and `--tree` are mutually exclusive, checked once parsing finishes. `--alphabetical` only affects `_create_use_string`'s `USE="…"` ordering (one combined bare-name-sorted list instead of enabled-first).
- `--color y|n`: Portage's `main.py` `argument_options` entry (`"choices": ("y", "n")`, `main.py:421`) -- the explicit override winning over `NO_COLOR`/`NOCOLOR`/isatty (see `color::resolve_havecolor`).
- `--verbose-conflicts`: Portage's bare boolean (`main.py`'s `y_or_n` group). Portage's `_prepare_conflict_msg_and_check_for_specificity` shows *every* parent atom of a slot conflict instead of one representative per collision reason, and drops the "(and N more ...)" / "NOTE: Use the '--verbose-conflicts' option" trailer.
- `--verbose-slot-rebuilds`: Portage's `y_or_n`, default `"y"`. Only `=n` suppresses the "The following packages are causing rebuilds:" block (`_show_abi_rebuild_info`).

## flags: rebuild triggers
- `--reinstall-atoms` (Portage `main.py`, `action: "append"` -> `depgraph.py:363-365` `WildcardPackageSet`): a matching already-installed package is forced to re-merge (see `resolve_pretend_graph`'s `reinstall_atoms`).
- `--useoldpkg-atoms` (Portage `main.py:713`, `action: "append"` -> `depgraph.py:370-371` `WildcardPackageSet`): prefer an existing binary over a newer unbuilt ebuild (see `portage_repo::set_useoldpkg_atoms`).
- `--rebuild-if-new-slot` (Portage `y_or_n`, default "y", `main.py:955`): the `:=` slot-operator auto-rebuild.
- `--rebuild-if-unbuilt` / `--rebuild-if-new-rev` / `--rebuild-if-new-ver` (Portage `true_y_or_n`, all OFF by default; precedence `main.py:958-975`).
- `--rebuild-exclude` (parent skipped) / `--rebuild-ignore` (dep never triggers).
- `--ignore-built-slot-operator-deps` (Portage `y_or_n`, default `"n"`, `main.py:470`; "Intended only for debugging purposes"): Portage strips the built `:=` operator parts so the scan finds nothing (same net effect). Threaded into `resolve_pretend_graph`.
- `--complete-graph` (Portage `true_y_or_n`, `main.py:155`/`878-881`, OFF by default): "completely account for all known dependencies" -- Portage's `create_depgraph_params.py:169-175` sets `myparams["complete"]`, which `depgraph.py::_complete_graph` turns into a forced deep walk (see `resolve_pretend_graph`'s `complete` param).
- `--ignore-world` (Portage `y_or_n` in `default_arg_opts` so a bare flag inserts `"True"`, `true_y_or_n` in `argument_options`, `main.py:164`/`486`/`928-929`; `create_depgraph_params.py:128-129` sets `myparams["ignore_world"]` only on `is True`): "Ignore the @world package set and its dependencies" (`man/emerge.1`) -- Portage's `depgraph.py:357-360` empties `_required_set_names` (dropping `@world`, which nests `@selected`/`@system`/`@profile`, Portage `_sets/__init__.py:97-98`, from the complete-graph seeds) and `:10107` skips the `@selected` uninstall guard. No `actions.py` handling, no `--complete-graph`/`--deep`/`--update` interplay, and no removal-action effect (Portage's `create_depgraph_params.py` returns early for `remove` before reaching the flag).
- `--complete-graph-if-new-use` / `--complete-graph-if-new-ver` (Portage `y_or_n`, `main.py:157-158`): Portage's `_complete_graph` reads `myparams.get("complete_if_new_*", "y")`; `None` = never given (on), `Some(false)` = `=n`.
- `--binpkg-changed-deps[=y|n]` / `--use-ebuild-visibility[=y|n]` (Portage `true_y_or_n`, `main.py:390`/`709`, plus `default_arg_opts` bare -> `y`): resolver-time overrides of an automatic default, applied via `portage_repo::set_binpkg_changed_deps_override` / `set_use_ebuild_visibility` (process-globals, the same env-free pattern `--useoldpkg-atoms` uses).
- `--selective` (Portage `true_y_or_n`, `_emerge/main.py:697`): no short alias (`-n` is `--noreplace`, Portage's own separate bare-boolean spelling of the identical meaning). Matches Portage's `create_depgraph_params.py` unconditional `if myopts.get("--selective") == "n": myparams.pop("selective", None)`, checked after every other trigger (see `selective`'s computation before the `resolve_pretend_graph` call). `--noreplace`/`-n` is Portage `main.py`'s plain boolean-options list (unlike `--selective`'s optional `y_or_n` value).
- `--changed-deps` (Portage `_emerge/main.py:405-407`; no short alias declared in Portage `main.py`), `--changed-deps-report` (`:409-411`), `--changed-slot` (`:413-415`), `--with-test-deps` (`:745-747`): all Portage `true_y_or_n` with the optional-value shape above.
- `--with-bdeps` / `--with-bdeps-auto`: both live in Portage `main.py`'s `argument_options` table, registered the same way -- not the optional-value `y_or_n` shape `--changed-slot`/`--with-test-deps` have.
- `--dynamic-deps` (Portage `y_or_n`; default "y" for a source install, `create_depgraph_params.py`; `--nodeps` forces it off at `:122`).
- `--implicit-system-deps` (Portage `y_or_n`, `main.py:490`, default "y"; `create_depgraph_params.py:120`): for a `--pretend` merge list this only shows up in `_merge_order_bias` (`depgraph.py:9279` early-returns) -- with `=n` the @system-first / reference-count sort is skipped and the list stays in discovery order. Threaded into the resolver.
- `--backtrack=COUNT` (Portage `type=int` / `valid_integers`, `main.py`): the resolver's retry ceiling; Portage's default (flag absent) is 20 (`_backtrack_depgraph` reads `myopts.get("--backtrack", 20)`); `--backtrack=0` disables backtracking. (An older comment here said the bare-flag default was 10 -- stale; the code default is `DEFAULT_BACKTRACK_MAX = 20`.)
- `--newrepo`: Portage `main.py`'s plain boolean "options" list, no value at all (unlike `--changed-slot`/`--rebuilt-binaries`, which are Portage `true_y_or_n`).
- `--emptytree`/`-e`: Portage `main.py`'s plain-boolean "options" list (short alias `e`, `main.py:58`; `create_depgraph_params.py:176-179`) -- useful for byte-for-byte comparison against Portage and for debugging resolution.
- `--keep-going`: Portage `main.py` `choices: true_y_or_n` (`insert_optional_args` consumes separate `y`/`n`; inline accepts `True`/`y`/`n`). Bare, `y` and `True` set it on, `n` off; `--keep-going=y`/`=n` are values, not refused as unimplemented (#1405), and a separate `y`/`n` is not an atom (#1404). Only meaningful alongside `--buildpkgonly` (without `--pretend`); see `emerge_build::run_buildpkgonly` -- portuale's simplified, no-cross-entry-ordering context makes the semantics much narrower than Portage's general mergelist-recalculation/resume-state machinery.

## flags: resolver inputs
- `--onlydeps-with-rdeps` / `--onlydeps-with-ideps` (Portage `main.py` `argument_options`, `choices: true_y_or_n` = `("True", "y", "n")`, no default): `true` = keep the key class, `false` = blank it for an `--onlydeps` root. Defaults are Portage's own (`man emerge.1`: with-rdeps enabled, with-ideps disabled). Without `--onlydeps` both are inert (Portage only ever consults them behind `pkg.onlydeps`). See the parse arms and `portage_repo::ResolveRequest`.
- `--oneshot`/`-1`: Portage's `Scheduler._world_atom` / `_DisplayConfig.oneshot`.
- `--depclean-lib-check y|n` (Portage `main.py:442`, `_DEPCLEAN_LIB_CHECK_DEFAULT = True`): with `n`, no-args runs add the `Depclean may break link level dependencies` advisory paragraph.
- `--misspell-suggestions` (Portage `y_or_n`, `depgraph.py:7037`, default "y"): `difflib.get_close_matches` via `_similar_name_search`.
- `--package-moves` (Portage `y_or_n`, `main.py:936`, default "y"): threaded via `portage_repo::set_package_moves_enabled` (a process-global, like `--color`), not the resolver signature.
- `--usepkg-exclude`/`--usepkg-include`: Portage `main.py` "A space separated list of package names or slot atoms", scoped to binary-candidate eligibility (see `filter_usepkg_exclude_include`, portage-repo). Portage `main.py` never gives `--usepkg-exclude` a short alias.
- S7 (#341): `--getbinpkg-exclude`/`--getbinpkg-include` parse with the same append shape (bare + `=`); portuale validates them with the strict family rule but does not model remote-fetch filtering (no S0 cell covers it).
- `--deselect=n` / `--deselect n`: consulted by `--depclean <atoms>` (Portage `action_depclean`'s `deselect = myopts.get("--deselect") != "n"`, default keep-behavior on).
- `--root-deps` (Portage `main.py` `choices: ("True", "rdeps")`, plus a bare form): `"True"` folds DEPEND/BDEPEND/IDEPEND into RDEPEND. For this EAPI-7+-only fork the distinction never matters: at EAPI 7+ (`eapi_attrs.bdepend`, `depgraph.py:4218-4238`) the `--root-deps == "rdeps"` `ignore_depend_deps` branch is inside `else: if eapi_attrs.bdepend`, so `=rdeps` is a complete no-op (at EAPI 7+ BDEPEND/IDEPEND genuinely target `/` and DEPEND targets `ESYSROOT` ≈ ROOT). See `root_deps_satisfied_atoms`.
- `--solver=<portage|pubgrub>`: portuale-only (Portage `emerge` has no `--solver`), special-cased in the apply loop rather than routed through `emerge_options.rs`, like `--shell`/`--json`. Picks the backtracking walk (default, the one Portage runs) or lu-zero's PubGrub bridge over the same repo facts (see `solver_bridge.rs`). (Until #755 a `resolvo` value drove lu-zero's resolvo bridge; deleted.)

## flags: binary packages
- `--usepkg`/`-k`, `--usepkgonly`/`-K`, `--binpkg-respect-use`: Portage `true_y_or_n` (bare flag, `=y`, `=n`). `--binpkg-respect-use`'s default ("auto", effectively on whenever `--usepkgonly` is NOT given, `create_depgraph_params.py:47-55`) resolves once `usepkgonly` is known.
- `--getbinpkg`/`-g` (Portage `main.py`, `y_or_n`): distinct from `--usepkg`, but Portage's depgraph makes a `--getbinpkg` binrepo's packages eligible the same way `--usepkg` does for `$PKGDIR`. `--getbinpkgonly`/`-G` implies binary-only (`usepkgonly`).
- `--buildpkg`/`-b` (Portage `true_y_or_n`): `Some(true/false)` = explicit; see the `!pretend` block. `--buildpkg-exclude`: Portage's own `InternalPackageSet`.
- `--rebuilt-binaries` (Portage default "auto-on" whenever `--usepkgonly`/`--deep`/`--update` are ALL given together, even with no explicit flag, `create_depgraph_params.py:185-193`). `--rebuilt-binaries-timestamp`: Portage `action: "store"`, numeric -- a Unix timestamp Portage `BUILD_TIME` values are compared against.
- `--quickpkg-direct` (Portage `y_or_n`, REQUIRED value, `main.py:604`, default "n") + `--quickpkg-direct-root` (Portage `store`, `main.py:608`, default = the running root's `ROOT`). Active when Portage's `actions.py:145-149` holds (`--usepkg` is True AND `--quickpkg-direct == "y"` AND target `ROOT` != source root); see `portage_repo::set_quickpkg_direct_root`.

## flags: autounmask
- `--autounmask-keep-keywords` / `--autounmask-keep-masks` / `--autounmask` (`--autounmask=y` means true here): defaults resolve where consumed, grounded against Portage `create_depgraph_params.py`'s own `autounmask`/`autounmask_keep_keywords` computation.
- `--autounmask-license` (Portage `y_or_n`, REQUIRED value): default `"y" if autounmask is True else "n"` (`create_depgraph_params.py`).
- `--autounmask-keep-masks` (Portage KEEPS masks by default, `autounmask_keep_masks` defaults `True`).
- `--autounmask-only` (Portage `true_y_or_n`, `main.py:813`): "only perform --autounmask" -- Portage's `actions.py:456`: resolve the graph, then `mydepgraph.display_problems(); return 0`. It forces the dry-run path; portuale's `display_problems` equivalent = the slot-conflict notice + the autounmask suggestion blocks (+ the unsatisfied-dep stderr notes already printed during resolution).
- `--autounmask-continue` (Portage `true_y_or_n`, `main.py:345`/`810`): "write the changes and keep merging" is gated on `"--pretend" not in myopts` (`depgraph.py:5796`), so under `--pretend` its only observable is the `actions.py:3772` warning against `--autounmask=n` -- but it also *implies* `--autounmask-backtrack=y` (`man emerge`), and that half IS observable here: it gates the backtrack loop's autounmask re-drive (`Config::autounmask_backtrack`).
- `--autounmask-backtrack` (Portage `choices: ("y", "n")`, REQUIRED value, `main.py:338`, disabled by default, `man emerge`).
- `--autounmask-use` (Portage `lib/_emerge/main.py` `"choices": y_or_n`, not `true_y_or_n`).

## flags: builds and actions
- `--shell bash|brush` (default `bash`): see `ebuild_phases::ShellBackend` (including why bash is the default). Special-cased in the apply loop rather than routed through `emerge_options.rs`, like `--json`. Threaded into the removal-hook (`pkg_prerm`/`pkg_postrm` under `-C`/`--unmerge`/`--depclean`/`--prune`/`--clean`/`--rage-clean`, plus the `FEATURES=unmerge-backup` `quickpkg`) and `--config` (`pkg_config`) paths -- every non-`--pretend` phase chain `emerge` can drive picks up the same backend.
- `--json`: NOT a Portage `emerge` option at all -- Portage has no structured-output mode for `--pretend`. Deliberately not routed through `emerge_options.rs`'s CLI-surface tables (unlike every other flag here), and given no short alias (nothing to bundle).
- `--buildpkgonly`/`-B`: plain-boolean shape like `--newrepo`.
- `--quiet-build[=y|n]` (Portage `true_y_or_n`, `main.py`): Portage's `Scheduler._background_mode` -- `n` never *disables* capture under `-j` >1 (`parallel_jobs` still forces it); it only matters for a single-job build.
- `--debug`/`-d` (Portage `main.py:1235`): `PORTAGE_DEBUG=1` (Portage's `bin/ebuild.sh` then runs `set -x` in every phase -- portuale threads it into the phase env, same as `ebuild --debug`) and `initialize_logger(logging.DEBUG)` (Portage's internal `logging.DEBUG` trace -- Python-implementation noise with no portuale equivalent and not part of the "same behaviour" contract, a documented no-op here). So `emerge --pretend --debug` is byte-identical to `emerge --pretend`.
- `--jobs[=N]`/`-j[N]` (Portage `main.py`, `valid_integers`): package *builds* for a plain source `emerge <atom>` (Portage's `_emerge/Scheduler.py` `_max_jobs`), `depend` phases for `emerge --regen` (Portage's `MetadataRegen` `max_jobs`, see `regen.rs`). Default 1 = portuale's long-standing strictly-serial build+merge loop; bare means "as many as the work allows" (`usize::MAX`, capped by the scheduler). Only the `install` phase runs in parallel, matching Portage; `--buildpkgonly` and the binary-merge paths stay serial (nothing to build in parallel). `--jobs=0` (Portage `main.py:1036-1039): means the CPU count.
- `--load-average[=LA]`/`-l[LA]` (Portage `main.py`, `type=float`): Portage's `_emerge/Scheduler.py` `_is_work_scheduled` / `JobStatusDisplay` load gate -- never deadlocks because one build is always allowed.
- `--search-similarity` (Portage `main.py:1088-1099`): Portage's `search.py` (`self.search_similarity = 80 if search_similarity is None else search_similarity`).
- `--fuzzy-search`: Portage's `action_search` (`fuzzy = myopts.get("--fuzzy-search") != "n"`). `--regex-search-auto`: Portage's `action_search` (`regex_auto = myopts.get("--regex-search-auto") != "n"`).
- Standalone actions (Portage `main.py` `myaction`): `--unmerge`/`-C` (`_UnmergeAction`, `myaction = "unmerge"`, dispatched to `run_unmerge_pretend`, not a modifier on ordinary resolution); `--depclean`/`-c` (`myaction = "depclean"`, to `run_depclean_pretend`); `--prune`/`-P` (`myaction = "prune"`, routed through the same `action_depclean` as `--depclean`, to `run_prune_pretend`); `--config` (`myaction = "config"`, `action_config` -- run `pkg_config` for one installed package, no short alias, to `run_config_action`; `--pretend` is refused before dispatch like `metadata` and `regen`); `--list-sets` (`myaction = "list-sets"`, print every defined package set name, sorted, one per line, `actions.py:3839`); `--search`/`-s` and `--searchdesc`/`-S` (`action_search`, `searchdesc`); `--check-news` (`actions.py:3844`, unread relevant GLEP 42 news items per repo); `--regen` (`action_regen` -> `MetadataRegen`, running each ebuild's `depend` phase; a write action that rejects `--pretend`); `--metadata` (`action_metadata`, the post-`--sync` cache transfer into Portage's `depcachedir`); `--sync` (prints "Functionality has moved to `emaint sync`." and exits 1); `--clean` (`action_uninstall` -> `unmerge` `unmerge_action="clean"` -- per slot, remove every version older than the newest); `--rage-clean` (fast `--unmerge`: same selection but skips `CLEAN_DELAY` + prerm/postrm -- invisible at `--pretend`); `--info` (`action_info`, no short alias).
- `--ask-enter-invalid`: Portage boolean flag (no value) -- `UserQuery.query`'s `enter_invalid` gate, reset at `run` entry.
- `--ignore-default-opts` (Portage `main.py:1352`).
- `--deselect`/`-W`: unlike `--verbose`, a bare flag turns the invocation into the standalone deselect action (Portage `main.py`'s "if myaction is None and myoptions.deselect is True: myaction = 'deselect'"; see `run_deselect`).

## fn apply_new_option_opts
- Backlog #503 (plan 02.442 S4): `--binpkg-respect-user-patches` (`true_y_or_n`, `main.py:152,400`), `--circular-deps-report` (`("text", "json")` optional value, choices `True`/`text`/`json`, `main.py:157,429`) and `--merge-wait-scope` (plain `store`, required value, choices `deep|system|toolchain|none`, `main.py:533`), new in Portage 3.0.83. `insert_optional_args` consumes the token after a bare `--binpkg-respect-user-patches` only when it is `y`/`n`, after a bare `--circular-deps-report` only when it is `text`/`json`; `--merge-wait-scope` takes whatever follows. Bare means `True`: `y` for the first, the default `text` for the second. Invalid values: argparse's `argument OPT: invalid choice: 'v' (choose from ...)` with the `'True'` choice listed for the first two; a missing scope value is `argument --merge-wait-scope: expected one argument`. Oracle: `LLM/evidence/2026-10-23-503/` (cells 01-24, casts + txt, Portage 3.0.83-r1 beside portuale).
- Portage 3.0.84 `--cycle-break` (prompts 1062-1065): `true_y_or_n` with optional value (`_emerge/main.py` 3.0.84 adds it to `insert_optional_args` and `parse_opts`), bare/`True`/`y` enables, `n` disables, default off. `cycle_break_given` records an explicit occurrence (including `=n`) separately so the parser's automatic charter 2a bootstrap stays out of the way when `--cycle-break=n` asks for the circular report and its hint.
- The three fields on `EmergeOpts` are stored and read by nothing, so they carry `#[allow(dead_code)]`: user patches wait for #509, the json report for #507, the merge-wait scope for #512 (`LLM/scope-cuts.md` CUT-8..CUT-10). Portage's `main.py` does not normalise `--circular-deps-report` (it keeps `True`), `depgraph.py:10461` only tests `== "json"`; portuale folds `True` into `Text` at parse time.

## fn apply_new_option_opts (#512)
- `merge_wait_scope` is live now: `merge_setup` maps it into `merge_options.merge_wait_scope` (unset means `Deep`), the `--resume` path replays the saved value, and the `-j` scheduler barriers on it. The field's `#[allow(dead_code)]` (if still present) is stale. CUT-10 in `LLM/scope-cuts.md` closes with #512.

## field version_action (#552)
- `--version`/`-V`: print the `Portage ...` line, exit 0.

## fn apply_query_opts --version (#552)
- Portage `_emerge/main.py`, `actions` (`version`); `run_action` prints the `Portage ...` line and exits 0.

## field status_action (#930)
- `--status`: the observability viewer; read-only like `--info` (privilege-exempt, updates-exempt, virtuals-silent, needs no atoms).

## fn apply_query_opts --status (#930)
- Portage `_emerge/main.py`, `actions` (`status`); dispatched last in `dispatch_queries`, so any other action wins and a combined `--status` is ignored.

## fn EmergeOpts::keeps_going
- 2026-12-27: `keep_going` is an `Option` so that `--resume --keep-going=n` turns off a saved `--keep-going` (`resume::merge_resume_opts`), as `buildpkg` already did. Portage: `resume_opts.update(myopts)`, the current options win.
