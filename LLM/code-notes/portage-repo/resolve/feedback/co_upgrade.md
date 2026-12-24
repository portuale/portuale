# crates/portage-repo/src/resolve/feedback/co_upgrade.rs
Co-upgrade (#698): installed holders of a pin follow an upgrade when each has a route; the route-less ones are named (#703).

## struct Route / fn can_merge
- #1232: a `||` group with an arm off the provider lets the holder follow, but the arm's packages must then be merged. A holder whose only way is a `||` arm got a plain rebuild, and the walk kept the installed arm on the old provider: `|| ( <lib-2 z )` with `z` not installed ended unmet after `-u lib`. `holder_has_route` now returns the atoms of `tree_follow_atoms` that nothing installed meets, and both solvers ask for them. A version whose arm has no visible ebuild is not a route. Owner 2026-12-24: merge the other arm rather than keep the provider back as Portage does. pubgrub merges `z` without rebuilding the holder; the default solver also rebuilds it.

## fn holder_routes
- Backlog #703: the one computation both solvers share. For one withheld provider it returns each holder's route and, when some holder has none, the `HeldBackNoRoute` record behind the "cannot follow" note. `co_upgrade_request` (default solver, holders from the skipped-update rows) and `holder_fix` in `solver_bridge.rs` (pubgrub, holders from the recorded deps the move breaks) both call it, so the rule "any route-less holder withholds the upgrade" and the note's content have one source.
- Record shape: a new `GraphResult::held_back_no_route` rather than a reason on `HeldBackUse` (#699). One group lists several holders and its closing sentence is a fact about the holder ("No visible version of X accepts ..."), whereas #699 has one consumer and a `Change USE:` command; a shared record would need an enum and two printer branches. The printer is `show_held_back_no_route` in `pretend/problem_reports.rs`, same quiet rule.
- The atom shown is the holder's recorded atom that rejects the new version, the first in sort order (a versioned `=cat/pkg-ver*` sorts before a `:slot/sub=` atom).

## fn co_upgrade_request
- Backlog #703: the notes are recorded before the `--backtrack=0` early return, so a run with no second walk still names the holder; with no world nothing is recorded (nobody is protected, #704 / #700). `driver.rs` keeps a note only for a provider that is still in the final `skipped_updates`.
- Pubgrub: a withheld provider is pinned to its installed version in the next solve round, so only the round that found the route-less holder knows it; `resolve_pubgrub_unstale` accumulates the notes across rounds and stores them on the final result. Pubgrub still prints no skipped-update block (#431 S1 cut); the note is filled from repo facts, not from the bridge's conflicts.
- Backlog numbers removed from the comment (original text): The request that lets every installed holder of a withheld provider follow its upgrade, when each of them has a route: the walk is run again with the holders as extra roots (`=cat/pkg-ver` for those that must move to a newer version, a forced reinstall for those a rebuild mends). Providers with a holder that cannot follow (or whose pin is a USE dependency) stay withheld. `None` when nothing is withheld or nothing can follow. Next to the request comes each `(holder, provider)` `(category, package)` pair, so the result of the second walk can name why a holder is in the plan. The notes (#703) name the holders that cannot follow, whether or not a second walk runs.

## fn request_updates

- Backlog #727 (owner decision 2026-11-12, smallest plan): the co-upgrade applies only to a provider the request wants updated. Portage `depgraph.py` `_want_update_pkg` returns `(arg_atoms or update) and not _too_deep(depth)`: an argument atom (or set member) naming the package, or `--update` within `--deep`. The depth of the provider is not known here, so `--update` counts only together with `--deep` (any value). The default solver calls it per skipped provider in `co_upgrade_request`; the pubgrub bridge calls it in `holder_fix` with the request as the user typed it (`asked`, without the atoms the holder pass added) and, when it is false, pins the installed version like a route-less holder (the #703 NOTE is still printed when a holder has no route). `-u` without `-D` therefore keeps a dependency provider, as Portage does.
- Backlog numbers removed from the comment (original text): Whether the request wants `provider` updated: it names the package itself (a command-line atom or a set member), or it is an `--update` that walks dependencies (`--deep`). Otherwise a withheld update stays withheld, the smallest plan (#727). Portage: depgraph.py, `_want_update_pkg` (`arg_atoms or update`, within `--deep`).

## fn name_holder_parents (solver_bridge.rs)

- Backlog #718 (a): `holder_fix` returns, next to the rebuild and atom lists, the `(holder, provider)` pair of every holder it routes; `resolve_pubgrub_unstale` collects them over its rounds and `name_holder_parents` adds the provider to `required_by` of the holder's row in the final plan, as `backtracking_resolve` does for the default solver (#713). `--tree` is not touched (owner decision 2026-11-12: it follows the real dependency edges).

## fn provider_atoms_accept
- Public since #769 S2: `portage-world`'s stale-binding scan (`rebuild.rs`, `Scan::judge`) uses it to decide whether a walked consumer's tree ebuild accepts the new provider, so a recorded pin the tree has let go is not a refusal. Differences from the holder route: the fast plan tests one candidate (the chosen ebuild) where the route searches all candidates of the holder; and it reads the tree with the planner's `||` reduction (`tree_reduced_atoms`) where the route's `provider_atoms` keeps every `||` arm as a menu (see #781 in plan `02.770`).

## module
- Backlog numbers removed from the comment (original text): Co-upgrade: an installed holder of a pin that an upgrade breaks may follow the upgrade instead of withholding it (backlog #698).  The decision uses repo facts only (no solver state), so every solver can share it. Charter property 1 (every kept package has its dependencies) holds either way; withholding is only needed when a holder cannot follow.

## fn holder_has_route
- Backlog numbers removed from the comment (original text): The version the installed holder `(category, package, version)` should move to so it can follow an upgrade of `provider` to the versions rendered in `new_provider` (`cat/pkg-ver:slot/sub::repo`): some visible candidate of the holder (a masked version is not a route the user can install, #774), in its installed slot and not older than it, whose `*DEPEND` names `provider` only in ways the new versions satisfy. A rebuild of the same version counts (its tree dependencies, not the vdb ones, are what binds).  A versioned atom on `provider` is a menu of acceptable versions (the `virtual/perl-*` shape): one of them must match. Unversioned atoms (`cat/pkg:=`, `cat/pkg:0`) must all match.

## fn tree_route_atoms
- Backlog numbers removed from the comment (original text): The atoms on `provider` that a candidate's tree dependencies *require*: every atom outside a `||` group, and for a `||` group the atoms of its arms only when every arm names `provider`. A group with an arm on another package can be met without the provider, so it constrains nothing (backlog #781).

## fn tree_follow_atoms
- Backlog numbers removed from the comment (original text): What the consumer's tree needs for the provider to be `new` (`cat/pkg-ver:slot/sub::repo`): `None` when an atom outside any `||` group, or a group whose arms all name the provider, rejects it; otherwise the atoms to ask for so that each group is met without a rejecting arm (the first arm that accepts the provider, else the first arm on other packages; backlog #808).

## fn or_group_with_an_arm_off_the_provider_constrains_nothing
- Backlog numbers removed from the comment (original text): #781: the `p569virt` shape, a version menu plus another package.

## fn follow_asks_for_the_arm_off_the_provider
- Backlog numbers removed from the comment (original text): #808: the rejecting arm is skipped, the other package is asked for.

## fn holder_follows (#827)
- `portage-world` asks the same route question as the resolver without a `CategoryGate`: the wrapper builds the quiet category list and calls `holder_has_route`, so the fast plan and both solvers share one rule (#823). Used by `portage_world::rebuild` (`Scan::hold_of`).

## fn pin_hold_request (#826)
- Plan `LLM/02.826-default-solver-pin-hold.opus.md`, review `LLM/02.826-review.md`. The default solver files recorded-pin refusals (`stale_pin_refusals`) but nothing used them to decide; this reads them after the whole pipeline (walk + `co_upgrade_request`), so a refusal that only appears after the co-upgrade walk is seen too. A consumer qualifies when its pin refuses the provider move, it has no ebuild-based route (`holder_has_route` is `None`), and it is not already reached (`slot_op_reachable`). #842: the earlier clause "the request wants the provider updated (`request_updates`)" is gone: on root `pull` with a plain `--update` the provider is not a request target (it moves because a planned package needs it), so the clause skipped the hold and the plan left `p573virt-1` unmet. The refusal itself says the provider moves; whether the user asked for it does not matter (owner rule 2026-11-28).
- The hold is made by reaching the consumer: its cp joins `config.complete_seed_atoms` only (what a world member is). `atoms` would file an unrequested `R` of the consumer and lose the skip WARNING; `set_args` changes the slot-operator scan's reach (review D5). Nothing else is added: the existing skip block then names `=provider-old* required by (consumer ... installed in ...)`.
- Owner rules (2026-11-28): the end state of a plan must be consistent, inconsistency only inside one run. So no request atom (versioned or not) disables the hold, and no package the plan installs does either: on root `pull` the walk plans the older `p569pull-1` with the provider kept at 5.42. There is no "plan requires the move" guard (the earlier plan's step 5/6 and the D1 follower exception were dropped with that decision). pubgrub and the fast plan still keep the old exception: backlog #840 and #841; pubgrub's `named` clause is #836.
- `--backtrack=0` used to file no refusal (the settle-tail scan was skipped), so no hold started there. #839 fixed in `step_unsatisfied_dead_end`: the scan runs for its refusals at every budget.
- `complete_seed_atoms` empty (no world): nobody is protected, no hold, as `co_upgrade_request`.

## fn hold_is_clean (#826)
- Belt over the held walk: its skipped-update rows must be rows of the first result or rows of a held provider (review D3 compared by category, package, slot and atom). There is deliberately no slot-conflict clause: `emerge =dev-libs/p569prov-5.44` on a held root ends in the slot-conflict abort, which is the hold working (owner Q1).

## fn hold_refusal (#826)
- When the held walk drops a world or requested package the first walk would newly install (no visible version accepts the kept provider), the plan must not end with the consumer unmet and must not silently drop the package ("masked or don't exist" would mislead). `backtracking_resolve` returns `Error::Detail` with the consumer and the provider named and "Unmerge <consumer>" as the one action; the CLI prints it and exits 1. Only the first pin is named. Fixture: `p826only` (`fixtures/repo/dev-libs/p826only`).

## fn hold_message (#840)
- The refusal text of `hold_refusal`, split out so `--solver=pubgrub` (`hold_failure` in `solver_bridge.rs`) prints the same words for the same situation: consumer and provider named, one action (unmerge the consumer), dropped package or request listed.

## fn hold_message (#841)
- Now `pub` and re-exported from `portage_repo`: `mrg --plan-world` (`portage-world` hold refusal) prints the same text, so the three paths (default solver, pubgrub, fast plan) share one wording.

## fn pin_holds (#837)
- `GraphResult::pin_holds` is `(consumer cpv, provider cat/pkg)` per held pin, copied from `PinHold::pins` in `backtracking_resolve` when the held walk replaces the first one. `show_skipped_updates` reads it to add `To let it move: emerge --unmerge <consumer cat/pkg>` to the provider's group in the skip WARNING; a provider the skip block shows for any other reason has no entry, so every other output is unchanged (probe `LLM/evidence/02.826/probe.sh` over every root, `LLM/evidence/02.841/`). Pubgrub fills no `pin_holds`: its NOTE (`held_back_no_route`) carries the same hint line.

## fn pin_hold_request (#838)
- Review D4 of `LLM/02.826-review.md`. The slot-operator scan files ONE refusal per consumer (`held_back` returns at the first pinned provider), so a consumer recording two pins named only the first provider; the held walk then also skipped the second provider, `hold_is_clean` saw a skip row of a provider that was not held, and the whole hold was discarded: the plan moved both providers and left the consumer unmet (root `dual`, `LLM/evidence/02.838/before/dual.df.health.txt`). `pinned_moves` now adds every other moved provider whose versioned pin in the consumer's recorded runtime text rejects the new version (a `:=` binding alone is mended by a rebuild, so it does not count). `hold_is_clean` stays as the backstop.
- Blocker removals (review D7, backlog #838) are NOT fixed here, on purpose. Root `blk`: the world's `p838blk-2` has `!<p569prov-5.44`, the walk meets it by unmerging the installed provider, and the out-of-walk `p573virt-1`/`p569virt-1` end unmet on both solvers. A prototype that refused such removals (`removal_orphans`: an installed package outside the plan whose recorded runtime atoms no remaining instance meets, added to `blocker_retry_seed_atoms` in the held walk and in the pubgrub bridge's blocker filing) worked on both solvers at every depth, but it moves ~40 pinned contract tests and 5 unit tests that pin the Portage `b` behaviour (`blockerpkg` unmerging `samepkg` while five installed fixtures still need it): an owner decision, so it was reverted. Evidence `LLM/evidence/02.838/`.
- The USE-conditional case of D7 (`flag? ( =p569prov-5.44* )`, flag on) needs no code: the first walk already reads the planned USE, merges the newer version and files the refusal, and the held walk plans the older one. Root `use` pins it.


## fn drop_menu_rows (#846)
- Root `pull`, `emerge -pv --update` (depth 0): the skip WARNING listed the `=p569prov-5.42*` arm of `p569virt-1` beside its binding, `-uD` did not. At `-uD` the walk picks the `||` arm off the provider (`~p569core-1.0`) for the consumer, so the arm on the moving provider is demoted; at depth 0 the consumer is not walked, the complete-graph selection keeps the installed arm, and the reverse-dependency scan files a pin and a row. The plan is the same (`LLM/evidence/02.844/before/`, debug prints removed).
- Not fixed in the scan: demoting those arms in `constraints_from_consumer` (tried first, `or_arms_with_a_way_out`) moved 13 unit pins that follow Portage's own choice (`tests_consumer_or_view`, `tests_consumer_pin_conflict`, `tests_p563`, `tests_p651`, `tests_p652b`, `tests_p656`), because the pin also decides what is held back. The rule is applied to the finished rows instead: the owner rule of #793 (Q1 (A)) says a `||` menu with an arm off the provider holds nothing back, the same test `tree_route_atoms` makes. A row whose atom is in the consumer's recorded text but outside `tree_route_atoms` is dropped unless it is the only row of its provider.
- Called at the end of `backtracking_resolve` for the plain and the held result, only under a plain `--update` (no `--deep`): without `--update` the same rows are what Portage lists and several pins (`tests_p563`, `tests_p656`) say so. Pubgrub prints no skip block. Tests: pmtest `test_838_a_plain_update_on_pull_names_only_the_consumer_that_cannot_follow`, unit `p846_an_or_arm_with_a_way_out_is_not_listed_as_a_holder`.

## fn pin_hold_request (#844)
- Supersedes the "NOT fixed here" paragraph of #838 about blocker removals: the prototype that only refused is replaced by `removal_orphans` (owner decision 2026-11-29 (A)): a consumer a depclean removes is unmerged in the same run, one it keeps refuses after the older owner version is tried. The ~40 pinned tests that moved are re-pinned in pmtest (docstrings cite the owner rule). See `removal_orphans.md`.

## fn refusal_text (#847, #852)
- #852: takes the consumers as a slice: one consumer keeps the old text byte for byte (`hold_message` is unchanged); several are listed one per line with the provider and the action once.
- The one frame of a refusal that leaves an installed consumer unmet; `hold_message` calls it with "no visible version of X works with it" (output unchanged byte for byte) and `blocker_refusal` (`removal_orphans.rs`) with "B blocks it, which a depclean would keep".
