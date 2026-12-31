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

## fn hold_message (#840)
- The refusal text of `hold_refusal`, split out so `--solver=pubgrub` (`hold_failure` in `solver_bridge.rs`) prints the same words for the same situation: consumer and provider named, one action (unmerge the consumer), dropped package or request listed.

## fn hold_message (#841)
- Now `pub` and re-exported from `portage_repo`: `mrg --plan-world` (`portage-world` hold refusal) prints the same text, so the three paths (default solver, pubgrub, fast plan) share one wording.

## fn drop_menu_rows (#846)
- Root `pull`, `emerge -pv --update` (depth 0): the skip WARNING listed the `=p569prov-5.42*` arm of `p569virt-1` beside its binding, `-uD` did not. At `-uD` the walk picks the `||` arm off the provider (`~p569core-1.0`) for the consumer, so the arm on the moving provider is demoted; at depth 0 the consumer is not walked, the complete-graph selection keeps the installed arm, and the reverse-dependency scan files a pin and a row. The plan is the same (`LLM/evidence/02.844/before/`, debug prints removed).
- Not fixed in the scan: demoting those arms in `constraints_from_consumer` (tried first, `or_arms_with_a_way_out`) moved 13 unit pins that follow Portage's own choice (`tests_consumer_or_view`, `tests_consumer_pin_conflict`, `tests_p563`, `tests_p651`, `tests_p652b`, `tests_p656`), because the pin also decides what is held back. The rule is applied to the finished rows instead: the owner rule of #793 (Q1 (A)) says a `||` menu with an arm off the provider holds nothing back, the same test `tree_route_atoms` makes. A row whose atom is in the consumer's recorded text but outside `tree_route_atoms` is dropped unless it is the only row of its provider.
- Called at the end of `backtracking_resolve` for the plain and the held result, only under a plain `--update` (no `--deep`): without `--update` the same rows are what Portage lists and several pins (`tests_p563`, `tests_p656`) say so. Pubgrub prints no skip block. Tests: pmtest `test_838_a_plain_update_on_pull_names_only_the_consumer_that_cannot_follow`, unit `p846_an_or_arm_with_a_way_out_is_not_listed_as_a_holder`.

## fn refusal_text (#847, #852)
- #852: takes the consumers as a slice: one consumer keeps the old text byte for byte (`hold_message` is unchanged); several are listed one per line with the provider and the action once.
- The one frame of a refusal that leaves an installed consumer unmet; `hold_message` calls it with "no visible version of X works with it" (output unchanged byte for byte) and `blocker_refusal` (`removal_orphans.rs`) with "B blocks it, which a depclean would keep".

## fn note_held_requirements

- 2026-12-29: under `-u` without `--deep` installed packages are not walked. A world update that needs a newer provider was only listed as "skipped due to unsatisfied dependencies" (`skipped_missing_deps`), with nothing on the provider or on the consumer keeping it (charter property 1). The provider comes from the missed atom; holders are installed packages a depclean keeps whose record accepts the installed version and not the wanted one; `holder_routes` builds the same note pubgrub prints. It runs after the plan is chosen and adds no request. A provider already named by a skip row is left alone. The CLI carries the note into the complete-graph second walk, which reports no missed updates of its own.
- 2026-12-30: "already named" (a skip row or an earlier note) is judged per installed slot, not per package: with two installed slots of one provider each held by its own consumer, the first note silenced the second (charter property 1). A slot that has a skip row still shows only the skip block.

## fn note_part_way_updates

- 2026-12-30: under `-u` without `--deep` on root `i1477w` the plan takes `p1477prov-2` and listed 3 only as a skipped update, while pubgrub printed the "not merged" note. The rows of a provider slot are replaced by that note only when the plan moves the slot to another version and `holder_routes` finds no route for any consumer in the rows; otherwise the skip block stays (root `dual`). It runs after every comparison between plans. Under `--deep` the default solver still prints the skip block for this root.

## struct Consumers

- 2026-12-29: one view of "who holds this provider" for `note_held_requirements` and `name_other_holders`: installed packages the plan leaves alone, that a depclean keeps, whose recorded runtime atoms accept the end version and reject the newer one. The reverse index is built once, on the first question; the depclean closure only when some holder exists. Host `-puDN @world` cost about 0.2 s on 14 s.
- `co_upgrade_request` does not use it, on purpose. Adding these holders there was tried and stopped the second walk on the `tests_p698` root, and that walk is what files the skip row naming the route-less `p573virt-1`; the note is dropped because the provider already has a block, so the consumer went unnamed.
- `note_held_requirements` has two sources. The missed-dependency rows need no `--deep`. The second one, under `--deep` and `request_updates`, judges every installed slot the plan has a row for and leaves below its newest visible version, also when the plan upgrades it to an intermediate one. Portage prints nothing there; charter property 1 asks for the consumer by name.

## fn name_other_holders

- 2026-12-29: under `-u` without `--deep` a skip row can come from a backtracking mask alone, which records only the parent the walk met (root `dual`: `p569virt-1`; `p838dual-1` never gets a pin, since the provider is masked before its pins matter). The extra rows are copies of the provider's first row with the other consumer and atom. They are added in `settle_plan`, after every comparison between plans, and before `drop_menu_rows`, which then drops the `||` menu atoms. Only installed consumers are added, and only for a plain `--update`: with `--deep` the reverse-dependency pins already list them.

## fn left_out_message (#1510)

`hold_message` without the `drop X from the request` action, for a package the fast plan leaves out on its own. `refusal_text` takes `request: Option<&str>` for this.

## fn explain_dropped_args
A set member the backtracking drops lands in `missing_args`, printed as
"masked or don't exist". That is false for one installed from a visible ebuild
and for one that only needs a held provider. Runs after
`note_held_requirements`; the search itself still reads `missing_args`.
It also gives each `skipped_missing_deps` row whose newer version needs a held
provider its holders (`SkippedMissingDep::held`): the bare row named no cause
(#1514). The row stays where Portage lists it; the cause and the command follow
under it.

## fn Consumers::holders (atom named)
The atom shown is one the installed provider meets and the new one does not.
The first atom that rejects the new one can be an unused `||` arm
(`=p569prov-5.38*` with 5.42 installed).

## fn co_upgrade_request (per slot)
Skip rows are grouped by `(package, slot)`: the consumer of one slot must not
withhold the co-upgrade of another (#1505).

## fn note_stopped_updates

- #1516: the pubgrub plan records no missed update, so it named only the held provider. This adds one `SkippedMissingDep` row, with its holder, per wanted installed package whose newest version needs a provider a held-back note names. Only under `--update`; a slot that already has a row is left alone. Called from `sound_or_default`.
- #1517: `explain_dropped_args` asks for the holders of `=cat/pkg-ver`, the skipped version. Asking by slot read the newest visible ebuild, which an argument such as `<a-3` leaves out of the plan.

## fn follows
The same route question as `holder_routes`, for the reports: a consumer with a route is not what holds the provider, so no command names it (charter property 5).

## fn settle_hold_commands
2026-12-31. It runs after `explain_dropped_args`, which fills the `held` rows that already carry a command. The `WARNING` keeps every `needs:` / `by:` pair on purpose (#563, #573, #656, #1488); only commands are narrowed.

## fn narrow_holders
A `held_back_no_route` note already lists the stuck holders and their command, and the printer chooses between the two, so the holders are left as they are then.

## fn name_skip_commands
The command goes into `pin_holds`, which the `WARNING` printer already reads. No command when another report gives one, or when a row is not an installed consumer.
