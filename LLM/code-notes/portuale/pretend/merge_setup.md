# crates/portuale/src/pretend/merge_setup.rs
The options every merge path shares: status mode, package and merge options, PORTAGE_TMPDIR.

## fn merge_setup
- `--noconfmem` (Portage `actions.py:3094-3097`, `settings["NOCONFMEM"] = "1"`) is ORed into `MergeOptions::noconfmem` after `from_env`, so both the CLI flag and an exported `NOCONFMEM` force re-protection of remembered config updates.
- Also rotates the resume list to its backup, as Portage does before a merge.
- Backlog #185/#197: Portage `Scheduler._status_msg` (`Scheduler.py:2387-2397`) precedes every status line -- the first `>>> Emerging ...` among them -- with a blank line, unless the scheduler is in background mode (Portage `_background_mode`: parallel `--jobs`, `--quiet`, or `--quiet-build=y`, except a one-package mergelist without `--quiet` -- see `emerge_build::scheduler_status_mode`). Backlog #185 ported only the first blank with a `jobs`/`quiet` approximation; backlog #197 generalizes the rule to every status line, and the merge functions own every blank through their `StatusDisplay::status()` -- including the first, so no blank prints here (fix round 1 removed the duplicate that printed a second blank before the first `>>>` line).
- `build_env`: the deterministic build-var set only, not every scalar (`PATH`/`HOME`/… are handled by `phase_env_vars` itself); `merge_one_source_entry` appends the per-entry `USE` on top.
- Backlog #333: Portage `dblink` protects `settings["CONFIG_PROTECT"]`, the resolved fold.
- Backlog #1372: `MergeOptions::apply_distdir` takes `DISTDIR` from the calling env over the resolved config, so the merge's fetch and phase env follow `make.conf`'s `DISTDIR`.
- The rotation branch is only ever reached for a non-`--resume` action (`--resume` returns early, well above).
- The compiler / make flags Portage puts in every build phase's environment, from the resolved config (make.conf + profile `make.defaults` + the `env` layer -- all folded into `Config::other_vars`). `merge_one_source_entry` appends the per-entry `USE` on top. Only the deterministic build-var set -- not every scalar (`PATH`/`HOME`/... are handled by `phase_env_vars` itself), and `FEATURES` stays out (portuale models it via its own `feature_enabled`, forcing `""` here).
- Portage `preinst_mask()`: `INSTALL_MASK` + the `no{man,info,doc}` `FEATURES` fold, from the resolved config (not the process env). Applied to every merged image before `CONTENTS` is recorded -- see `ebuild_merge::apply_install_mask`.
- Portage `_grab_pkg_env` into `configdict["pkg"]`: a `package.env` entry matching a build-bound package layers its env file's build vars over the run-wide set above. `emerge_build::entry_package_env_vars` does the per-entry atom match.
- Portage `actions.py:664-672`: right before a fresh, non-`--resume` merge starts, an existing multi-package `mtimedb["resume"]` (left over from some earlier, abandoned run) is preserved as `resume_backup` rather than just being silently overwritten once this run's own outcome gets recorded -- `emerge --resume` can still recover it later if this run wasn't actually meant to replace it.

## fn show_nothing_to_merge
- #1170: on a remote run the deferred arm records on the stand-in `ROOT`; the wrapper then sends the new lines to the client (`remote::ClientWorld`). Before recording, it also ships pending package moves via `ClientWorld::ship_pending_moves`, for both the plain and deferred arms.
- An empty plan: Portage's "Nothing to merge" notices and exit.
- Deferred arm: Portage `actions.py:526` blank prints on the prompt shape too (`prompt` stays `None`, so `UserQuery` is skipped), then falls through to the `resume_backup` rotation and `saveNomergeFavorites` (`:664-675`).
- Backlog #232, second half: Portage `depgraph.saveNomergeFavorites` (`depgraph.py:11305-11402`) records the world-candidate favorites that stayed unmerged. Its suppression set (`:11308-11317`) is `--buildpkgonly` / `--fetchonly` / `--fetch-all-uri` / `--oneshot` / `--onlydeps` / `--pretend`: `--pretend` never reaches this branch; `--fetchonly` / `--fetch-all-uri` run their own action and return before this point. Under `--ask` the prompt moves here (`:11376-11386`): a "No" (or EOF, which `ask_yes_no` folds into the same decline) records nothing -- the run still succeeds, the rotation already happened.
- Backlog #232 review (Important-2): Portage's record skips non-candidate sets (`depgraph.py:11366`).
- Plain arm: Portage's own `print()` before the message (`actions.py:518`); the backlog #185 `actions.py:526` blank only covers the no-prompt shape, and `ask_confirm`'s own opener never runs.
- Its own suppression set (`:11308-11317`) is `--buildpkgonly` / `--fetchonly` / `--fetch-all-uri` / `--oneshot` / `--onlydeps` / `--pretend`: `--pretend` never reaches this branch, `--oneshot` / `--onlydeps` already keep the deferral gate above at bay (Portage's folded variable, `actions.py:257`), and `--fetchonly` / `--fetch-all-uri` return before this point, so only `--buildpkgonly` still suppresses here.

## S6 (351-MARK): PORTAGE_QUIET follows --quiet
- `merge_setup` threads `PORTAGE_QUIET=1` into `merge_options.build_env` only when `opts.quiet` (Portage `doebuild.py:500-501`, `noiselimit < 0`); the phase env no longer sets it by default, so `__vecho` markers print. `--quiet-build` stays a pure log redirect (`capture_log` in `merge_run.rs`), never `PORTAGE_QUIET`.

## merge_wait_scope threading (#512)
- `merge_setup` maps `opts.merge_wait_scope` (unset → `Deep`) into `merge_options.merge_wait_scope` for the `-j` scheduler; `merge_run` saves the same value into the resume `myopts` (fresh save and failure re-save, source and binpkg paths), and the `--resume` path replays it. Portage: `_emerge/Scheduler.py:257`.
