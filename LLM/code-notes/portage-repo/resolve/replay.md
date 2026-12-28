# crates/portage-repo/src/resolve/replay.rs
Fail-fast replay of the best pass.

## fn replay_use_of
- Backlog #244. `merge_order::replay_create_graph`'s USE model: `ctx.config`, never a pass's autounmask-tiered view. An installed or binary package's USE is fixed, so the replay does not check use-deps against it.

## fn replay_walk
- Backlog #244. Portage's `_create_graph` walk over `entries`.

## fn pass_has_use_changes
- Backlog #244.

## fn breakage_clean_params
- Portage's `_autounmask_breakage` (`depgraph.py:12262-12280`): `myparams["autounmask"] = False`.

## fn run_breakage_clean_pass
- Backlog #244. Portage's clean pass after an autounmask breakage runs with `allow_backtracking=False` (`depgraph.py:12270-12279`). Portage builds the clean depgraph with no `backtrack_parameters` at all: none of the search's masks or config carries over.

## fn fail_fast_truncate
- Backlog #244. Portage's `_create_graph` returns at the first dependency that fails (`depgraph.py:3254-3271`, `:3483-3522`); portuale's pass walks everything and classifies afterwards. This runs on the breakage clean pass (autounmask off).
- Keeps the unsatisfied-dependency report of the first failing atom with its own dep chain (Portage's `_get_dep_chain` from the failing parent up the admitting edges to the argument); the other failing atoms were never reached.
- Slot conflicts: instances and parents in admission order (Portage's package tracker insertion order); a conflict the walk would only have formed after the failure never existed.
- Leaves `result` untouched when the replay finds no failure or the pass has no report for the failing atom (nothing provably better).
- Backlog #609 (2026-11-06): the cut itself is `truncate_to_replay`. It now knows `masked_deps` (a masked failing atom is a report too; the masked report of the failing atom is kept with the replay's chain, the rest dropped, instead of clearing them all) and rewrites the abort reason to `MaskedDep`/`UnsatisfiedAtom` by which report survived. Every `NoVisibleCandidate` dependency other than the failing one lands in `GraphResult::fail_fast_unreached`, so the merge-list abort loop prints no bare `!!! no visible ebuild` line for it.

## fn fail_fast_truncate_final
- Backlog #609. The same cut on the search's final results (`--backtrack=0`, a settled pass, the best-run re-pass, the two `--autounmask-backtrack=n` stops): Portage's `_create_graph` stops at the first failure on every pass (D:3269-3284, `_add_dep` D:3535), not only on the breakage clean pass. The walk folds the pass's USE changes when autounmask suggests them (`walk_flips` in `driver.rs`), so a takable USE miss is no stop (`r594qtop` default keeps the `maskeddep` block after the USE change, as Portage does).
- Skipped in complete mode: `_complete_graph` calls `_create_graph(allow_unsatisfied=True)` (D:3418-3420), so a miss found there never stops a walk. Skipped when the first failure's parent is not merge-bound: the installed-parent escapes (D:3437-3456 complete mode, D:3475-3486 runtime-masked installed parent) keep Portage walking.
- Probes and Portage captures: `LLM/evidence/2026-11-06-sweep/609/`.
- Also skipped when the first failure is a `||` edge (2026-11-07 follow-up): `_pop_disjunction` picks the branch, which the replay does not model. Without the guard `-uD dev-libs/opartly` reported the installed branch's `opartlya` and dropped the restart (0/20 vs Portage 1/20); with it the result is the pre-#609 one, which still prints both `||` branch misses where Portage prints one (#668).

## fn replay_conflict_use_display
- Backlog #264. Portage's `pkg_use_display(pkg, modified_use=...)` (`_pkg_use_enabled`), grouped into `USE` + `USE_EXPAND` like every other conflict line. The merge-row display (`GraphEntry::use_expand_display`) is the wrong helper: it is Portage's `_create_use_string`, which knows only `IUSE`-declared flags and drops unchanged ones at plain `-p`, while Portage renders the conflict block through `pkg_use_display` (implicit-expand groups included, every flag shown).
- The modified set is the walk-time effective USE (`candidate_iuse_and_use`, the same source `skipped_update_use_display_for` assembles) overridden by the entry's own `use_flags_display` states -- the replay flips land there first (`apply_replay_flips`), and only `IUSE`-declared flags can flip (the flip loop skips anything outside it, same as Portage's changed-state reporting).

## fn replay_slot_conflicts
- Backlog #244. A slot-conflict block as Portage's package tracker holds it after the replayed walk (see `merge_order::replay_create_graph`): includes a requester whose use-dep the instance no longer satisfies once a later requester's autounmask change flipped it (Portage keeps the edge; the conflict block lists and marks both). Each instance's `USE="…"` is the flip-applied `pkg_use_display` (backlog #264: Portage's `_pkg_use_enabled` through `UseFlagDisplay.pkg_use_display`, grouped, not the merge row's `_create_use_string`).
- The block is built after the walk `r` replayed over `entries` (see `merge_order::replay_create_graph`): instances in admission order, each instance's parents every edge that landed on it in walk order. Conflicts or instances the replay cannot place are left as they are.

## fn apply_replay_flips
- Backlog #244. `r.needed` beyond the ones `base` already carried in from earlier passes. The row's and the slot-conflict block's `USE="…"` show the changed state (Portage's `_pkg_use_enabled`). Portuale's walk skips the flip when the requester's atom first lands on another instance of the slot, hence the `changes` recording.
- Backlog #613: a flip the pass's own walk already folded (every new flag already holds its wanted state in `use_flags_display`) keeps the walk's display, which marks changes against the installed instance (`USE="x*"` on an `R` row); re-rendering it (`rerender_flipped`, `installed: None`) printed every flag (`USE="x -y -z"`). The change record is still pushed (deduped by atom and token). Shape: world-B `abk0d` with default options, `LLM/evidence/2026-11-07-613/def.*`.

## gate threading (#571)
- Replay lookups use `ctx.repo_candidates`.

## fn replay_slot_conflicts (#761)
- The parent entry's `source` is no longer copied into the conflict record (`SlotConflictParent::parent_source` was removed); the renderer reads the kind from the settled entries (Portage: `resolver/slot_collision.py`, `_prepare_conflict_msg_and_check_for_specificity`).

## fn apply_replay_flips (per version)
- `WalkReplay::flipped` holds the entries a change was needed on. `needed` is keyed by `cat/pkg` only, so without it every planned version of the package was flipped and an unneeded `=dev-libs/l-1 x` was asked (backlog #1418). When an earlier walk found the change, no entry is named and all are taken, as before.
