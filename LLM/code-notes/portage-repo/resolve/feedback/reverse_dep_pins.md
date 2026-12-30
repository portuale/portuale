# crates/portage-repo/src/resolve/feedback/reverse_dep_pins.rs
Reverse-dependency pins: an upgrade breaking an installed consumer's recorded dep is pinned or dropped.

## fn apply_enforced_pin (backlog #656 leg (a) early apply)
- One enforced pin's application to the search state (positive `slot_constraints` atom + the mask on the merge-bound version it breaks + the `reverse_dep_masked` latch + conflict parents), extracted verbatim from the old `step_reverse_dep_pins` loop body. Shared by the ordinary pin step and the holder-open early apply in `collect_feedback_inner`: both sides latch through `reverse_dep_masked`, so a pin applied early re-applies as a no-op later. No signature changes anywhere (the queue/enqueue contract and the feed/backtrack params are untouched -- Task-3 STOP-clause diligence).
- Backlog numbers removed from the comment (original text): Apply one enforced pin to the search state (positive constraint plus the mask on the merge-bound version it breaks). Shared by the ordinary pin step and the holder-open early apply (backlog #656 leg (a)): both latch through `reverse_dep_masked`, so a pin applied early is a no-op later.

## fn step_reverse_dep_pins
- Portage `_complete_graph`'s installed-universe walk reaching `_slot_operator_check_reverse_dependencies`: an upgrade this pass picked breaks a dependency an *installed* package -- one nowhere near the requested atom's own tree -- already records against it. Portage sees such an atom because complete mode (auto-enabled by any installed-package version/USE change) deep-walks `@world`/`@selected`/`@system` and pulls every *reachable* installed package into the graph as a nomerge node (#54: not the whole installed universe -- see `reverse_dependency_constraints`'s own notes), contributing its recorded atoms to `_parent_atoms`; portuale finds them with a direct vdb reverse scan instead and feeds them back here as positive enforcement atoms (C1: they stay in the positives bucket -- they are not masks), which is precisely what parent atoms are. The re-resolve then picks the highest candidate satisfying them -- normally the installed version, so the entry settles as `AlreadyInstalled` -- and drops whatever the rejected version had dragged into the graph. `reverse_dep_masked` latches every constraint already added, so a pass that finds nothing new falls through and the loop terminates.
- A pin jointly unsatisfiable with this pass's hard requirements (an explicit versioned request, or a dependency only a newer version satisfies) is dropped instead of enforced: Portage merges the hard-required version anyway and reports the broken consumer against the installed instance. Dropped pins accumulate in `dropped_pins` for that residual report (see `build_residual_slot_conflicts`); they never enter `slot_constraints`, so the hard-required version is never masked into invisibility.
- #24 S4: rule 4 of `_eliminate_rebuilds` checks every parent atom of the rebuilt pkg, and Portage's complete-graph nomerge consumers are part of `_parent_atoms`; these are the pins carrying their atoms. Cloned before the loops consume the vectors.
- Backlog #90 (S2) + #92: retain every enforced pin (deduped like `dropped_pins`) so `assemble_result` can report the upgrades they withhold -- no conflict ever forms on that path, so without this the withhold would stay silent.
- Backlog #205: Portage's "Record missed updates" tail (`lib/_emerge/depgraph.py:2085-2106`) -- a version the re-resolve drops for the enforced pin is reported through `_show_missed_update_slot_conflicts`. Record the rejection as a slot-conflict-style mask on the chosen version (parents = the enforcing consumer), so the existing `backtrack_missed_updates` derivation renders the `WARNING` row. The positive pin above still drives selection; the negative excludes nothing the pin does not already exclude. Gated on a live search like every mask (Portage `_allow_backtracking`); budget-free like the RevDep feedback it rides.
- C1: enforced pins are positive enforcement atoms (the consumer's recorded atom must keep matching), not masks -- they stay in the positives bucket, exactly like the solvable-conflict wants above.
- Backlog #568: the enforced-pin "Record missed updates" mask carries the
  pin's `built_render` atoms as extra parents ahead of the pin's own (the consumer-pin record uses the same order, see `file_consumer_pin_conflicts`), so
  the skip block prints the built `:S/SS=` form first, like Portage's
  missed-update parents. Constraint path untouched (`slot_constraints`
  still takes `pin.atom` only).
- Backlog #209: a distinct variant (see its own notes) so the driver can feed these pins back in-pass under `--backtrack=0`, where every other feedback kind still settles.

- #573: the mask's parent rows are per consumer. The creation latch stays keyed `(cp, atom)` (it gates `slot_constraints`), but `reverse_dep_conflict_parents` keys the rows by `(cp, atom, consumer)`: a later consumer with the same atom appends its pairs to the existing `MaskReason::SlotConflict` entry (sorted and deduped, since `MaskReason` is compared in tests). Report-only pins (`ReverseScan.report`) take the same path but never create a mask: they only append to one an enforced pin made.

## fn live_reachable_consumers
- Backlog #676: the closure is also seeded with the deps of the merge-bound entries (`GraphEntry::deps`, the `||` arms only when `walk_chosen`), because Portage's complete graph adds an installed package once a graph node depends on it. Without it an installed package reached only through a new package (`p590vpull-2` -> installed `p590vpar` -> its virtuals) was no consumer, and the plan broke the virtual's `=5.42*`/`=5.38*` arms with no warning. Taking every `||` arm instead of the chosen one broke #643/#647 (a dropped arm cannot pin). Backlog #700 (2026-11-11) removed the gate on non-empty `slot_op_reachable`: with an empty world (no complete seeds, no `@system`) the closure starts from those merge-bound deps alone (`merge_bound_dep_atoms`), so the same ROOT with `world = []` also holds `p590vprov-5.44` back (charter property 1 holds on any ROOT). With a world the seeds are unchanged and the diff is unreachable. The pubgrub bridge's `holder_fix` takes the same seeds from the same helper. `co_upgrade_request` keeps its gate (#704, owner: leave as is). The test helper `complete_request_in` now builds its first walk with `backtrack_max = 0`, because that walk models Portage's pin-free main walk and the open gate would otherwise protect it.
Backlog #490. Portage's `_complete_graph` pulls in an installed package only through a graph node's dependencies, and an installed package this run replaces is not a node. The pre-merge closure (`ResolveCtx::slot_op_reachable`) still walks through such packages, so an installed leaf that only a replaced parent needs (karchive's pin from `kdoctools-6.30.0` via `kded-6.30.0`) kept pinning the provider's old version; the dropped pin survived across passes and printed as a slot conflict at the end. The live closure re-closes the same seeds with `InstalledReachability::reachable_without`, skipping the cps the pass merges. The one per-pass scan (`scan_reverse_dependencies`) uses it. The `ResolveCtx` stub in the unit tests passes `slot_op_seeds` derived from its reachable set.
- Backlog numbers removed from the comment (original text): With no complete seeds the closure starts from the merge-bound entries' own dependencies only (#700).

## struct ReverseScan / fn scan_reverse_dependencies
- #573: `report` holds the missed-update parent atoms Portage records without constraining the merge. `portage_complete` is computed once per pass here (`ctx.portage_complete(&pass.entries)`) and shared by the scan and the report gate.
- One reverse-dependency scan per pass, run at the top of `collect_feedback_inner` and handed to the two consumers: the early dropped-pin collection (a pass with slot conflicts returns before the pin step, so its dropped pins would otherwise never reach the next pass) and `step_reverse_dep_pins`. Before the consumer-pin route there were two scans on a settling conflict pass.
- Backlog #656 leg (a): `holder_open` is the enforced subset filed through the holder-open branch (`RevDepPin.holder_open`). `collect_feedback_inner` applies it before the seed feed (see its notes); the pin step re-applies the same pins through the shared latch, a no-op.

## fn file_consumer_pin_conflicts
- Replaces `dropped_pin_mask_restart` and its gates G0 and G1 (the mask-and-restart over a dropped pin). Portage backtracks over a consumer atom the merge contradicts with `_slot_confict_backtrack` (`depgraph.py:2220-2304`): the conflict atoms are the parent atoms of every slot node, the installed consumer's included (D:2160-2165, D:2238-2245); one choice per package, highest version first (D:2235), then a stable ascending sort by conflict-atom count (D:2273); one backtrack node per choice, the last popped first (B:136, B:185-195). So a contradicted pin is now a residual slot-conflict record fed through the ordinary conflict steps.
- The record is the one `build_residual_slot_conflicts` builds: merge instance and the installed instance, taken from the raw vdb whatever its backtracking mask (Portage re-adds it in `_complete_graph` without a mask check, D:8803-8834 -- that is what makes the same conflict form again after a "mask the installed instance" choice, and Portage's 4/20 on the T2/T3 shapes). The installed instance's parents are the consumer's selected atoms plus its built `:S/SS=` atoms verbatim, sub-slot kept (D:2189-2197); the pin's `built_render` supplies them.
- Appended after the walker's own conflicts (`file_after_walker_conflicts`); `step_slot_conflict_backtrack` takes `slot_conflicts[0]`, Portage feeds back only the first conflict (B:180-185). A walker record of the same slot and instances keeps its place and takes the installed parents. The chain runs the ABI step once more when a record was filed (D:2208-2214).
- Not filed in a pass with a missing, masked, USE-unsatisfied or plain-miss dependency, with a pending missing-dependency trigger, with a fresh autounmask change, or with a newly enforced pin (D:5691-5696, D:12407-12411; Portage solves the solvable conflicts first, D:2131). Backlog #613 narrows the last clause: a newly enforced pin whose installed instance misses a merge-side atom files through `fresh_pin_conflicts` instead (see below). That is G0's predicate moved to this site; G1 is gone, since an argument-only want is now a conflict atom like any other.
- G2 (`or_branch_superseded`, which re-read the consumer's dependency strings with the same layering as `constraints_from_consumer`; a merge-graph predicate that dropped pins from a `||` arm the merge satisfies elsewhere) is gone (#580 10b). The consumer's `||` is now chosen the way `dep_zapdeps` chooses it (`rev_dep_or.rs`), so a stale alternative never becomes a pin, and `dropped_pins` carried over from an earlier pass was chosen the same way.
- `dropped_pins` and `reverse_dep_pins` do not grow in a loop pass: the pin is already there, and `params_equal` compares both, so a grown copy would make the duplicate node a new one. The record's parents are sorted for the same reason.
- Counts, Portage 3.0.83 against the printed count (`backtrack: N/20`): the search makes Portage's tries on every cell of the plan's count list, but the driver's exit count (`passes - 1`) stays one short when the last pass is a failed walk with nothing left to explore. See `driver.md`, "exit count".

## fn or_branch_vdb_deselected_set
- #580 10b: the pin scan no longer calls this; it chooses with `dep_zapdeps`'s view (`rev_dep_or.rs`). The only caller left is the slot-operator probe of an installed parent (`installed_parent_update_probe.rs`), because the probe task S0f was skipped. The "installed-preferred" claim below is **not** what Portage does: `dep_zapdeps` ranks by availability in the view (T1: the installed arm is replaced and loses), and this predicate stays an approximation there. History:
- Backlog #569 (C1 portuale-only half): the pin scan fanned every `||`
  branch out into its own pin, so non-selected arms (`=5.38*`/`=5.40*`,
  15 portuale-only lines on the bed XML-Parser probe) printed as conflict
  parents while Portage prints only the vdb-selected arm. Portage
  `dep_zapdeps` (`dep_check.py:339`) resolves each `||` group once,
  installed-preferred, and only the selected arm ever becomes a parent
  atom. This set holds the demoted arm texts (verbatim plus
  constraint-normalised, so the flat token and the stripped pin text both
  compare equal); the scan skips them before any constraint or rendering
  logic runs. Empty (today's behaviour) when the depstring holds no `||`,
  fails to parse, or selects nothing — a group no arm satisfies keeps all
  its arms, the conservative direction.
- Selection predicate (`or_member_matches_installed`): a plain atom
  matching any installed instance of its own package (full
  `cp-ver:slot/sub::repo` candidate strings from `installed_refs`),
  a conjunction only when every leg matches, a nested `||` when any leg
  does; blockers and unparseable text never match. Demotion needs a
  *sibling* that matches — one satisfied arm keeps its pin (`=5.42*`
  still withholds), the rest go. Same-package menus and cross-package
  alternatives share the rule (the `~perl-core` arm demotes the same way);
  G2's merge-graph predicate is untouched and still guards the restart
  site. Walks the shared `reduced_dep_tree` (same reduction the scan's
  flattening uses).
- Non-goals: no dep_zapdeps preference-bin ordering beyond
  installed-match (first-listed vs best-ranked among several satisfied
  arms is not modelled — every satisfied arm keeps its pin). Demotion
  runs before any pin exists, so the abort path
  (`build_residual_slot_conflicts`) loses the demoted arms too — matching
  Portage, which never records them as parent atoms anywhere. The `||`
  groups come from the shared `reduced_dep_tree` (same reduction the
  scan's flattening uses); only the `AnyOf` walk is local.

## fn or_member_matches_installed
- See `or_branch_vdb_deselected_set`: the vdb-satisfaction test with the
  `All`/`Any` recursion spelt out.

## fn or_member_flat_atoms
- See `or_branch_vdb_deselected_set`: flattens a demoted member
  (through conjunctions) to the atom texts the scan would otherwise pin.

## gate threading (#571)
- The `ReverseDependencyConstraintsArgs` site uses `ctx.gate()`.

## fn fresh_pin_conflicts / pin_splits_the_slot / installed_misses_a_merge_atom (backlog #613)
- Portage meets a complete-graph consumer's atom the merge version breaks as a slot conflict in `_process_slot_conflict` (D:2150-2205): every slot node that fails some parent atom is a conflict package. When the installed instance also fails an atom of the merge version (world-B `abk0d`: installed `A-1` misses `abk0d`'s `>=A-2`), both are conflict packages and `_slot_confict_backtrack` (D:2220-2279) files one choice per package, highest version first, then a stable sort by conflict-atom count; the backtracker pops the last choice first (B:126, B:185-195). So Portage restarts on `{A-1}` (and its similar `A-1` ebuild) before `{A-3}`: `2/2`, `2/20`, `2/3`, where the old single-mask pin step gave one restart.
- When the installed instance matches every merge-side atom only the merge version conflicts, Portage has one choice and the pin step's single mask is that choice (the `#210` changed-slot and `#573` p569prov cells: installed `1.0:0/1` / `5.42` match the bare argument atom). Those keep the old route; a first try that filed every newly enforced pin as a conflict broke them (portuale reinstalled with no skip notice).
- `pin_splits_the_slot` builds the pin's record with `build_residual_slot_conflicts` and asks whether the installed instance fails an atom of the merge instance's parents (`match_from_list` on the partial `cat/pkg-ver:slot/sub`; an unparseable atom counts as matching, the conservative side).
- Filed only on a pass whose walk did not stop (`pass_has_unsatisfied_dep`), whatever USE change the pass folded: Portage's infos carry `config` and `slot conflict` together on the first pass (R6 trace, `LLM/evidence/2026-10-26-575-residues/r6/abk0-search-gap.md`). The dropped-pin route keeps its own gate (`consumer_pin_conflict_may_feed_back`).
- With backtracking off (`--backtrack=0`, the best-run re-pass) `scan_reverse_dependencies` moves such a pin from `enforced` to `dropped`: nothing chooses between the two packages, so the merge version stays and the assembly-time residual record prints the conflict, as Portage does (`bt0` and `aby-bt1` cells). Pins whose installed instance satisfies the merge side keep the #209 in-pass feed.
- Probes: `LLM/evidence/2026-11-07-613/` (8 option cells plus 5 plain-shape cells with `x y` preset, Portage 3.0.83 and portuale before/after).


## fn merge_use_meets_pin
- Backlog #695. The version-only `match_from_list` never sees `[use]` deps, so a USE-break pin matched the merge instance it breaks and no mask was filed. The check reads the flags the entry displays (a binary's baked USE included, not the ebuild's), so a `-nginx` binary of an installed `+nginx` twin is masked and the installed instance stays. A pin with no `[use]` deps is met by its version match alone.

## (see source)
- Backlog numbers removed from the comment (original text): The enforced subset filed through the leg-(a) holder-open branch (bare demoter + tree-present requirers): applies before the seed feed, which would otherwise discard it (backlog #656).

## fn pin_is_build_time_only / scan_reverse_dependencies (build-time pins)
- Backlog #1070 (the go part): `dev-util/scc` (installed, in world, overlay `guru` not configured, so no ebuild and no binary) records `>=dev-lang/go-1.24.11:0/1.27.1=` in `BDEPEND`. Under `--with-bdeps=y` the reverse scan made it an installed-consumer pin on go: enforced it held go at 1.27.1, dropped it filed a go slot conflict (`file_consumer_pin_conflicts`), the search masked go 1.27.5 and the `kube*` binaries fell into missing dependencies. Without `--deep` the first walk is the plan and the pmtest fixture `test_1070c_...::test_without_deep_...` ended with no rows and `p1070ctool` "masked or don't exist"; with `--deep` the run was only rescued by `withholds_only_for_build_time_pins` (`pretend/resolve_phases.rs`) dropping the seeded walk.
- Now `scan_reverse_dependencies` drops every pin whose atoms the consumer records in `DEPEND`/`BDEPEND` only (`installed_binding_is_build_time_only` on the verbatim atom and every built `:S/SS=` render): charter property 1 holds without them, since a built package keeps working without its build dependencies, and property 3 asks for the newer provider. Portage marks a built package's build-time deps `optional` (`_add_pkg_deps`, `depgraph.py:4286-4304`) and `_add_dep` drops an optional dep it cannot satisfy from the graph (`depgraph.py:3410-3413`); in complete mode `_select_pkg_from_graph` finds no graph or kept installed package for the replaced go, so scc's binding pins nothing there either.

## fn holds_back_a_rebuild
- A same-version rebuild needs no search to hold: the installed instance meets the argument and the holder alike (Portage `_solve_non_slot_operator_slot_conflicts`, run with `--backtrack=0` too). Before #1197 the pin was filed as dropped at `--backtrack=0` and the rebuild stayed in the plan with no warning.

## fn slot_scoped_pin_atom (#1459)
The slot was appended to the whole atom, so `<c/p-2:=` became `<c/p-2:=:0` and `c/p[f]` became `c/p[f]:0`: both unparsable, so the pin was silently lost. `with_slot` puts the slot before the repository and the flags.

## fn drop_abandoned_pins (#1472)
2026-12-28: `live_reachable_consumers` follows every `||` arm, so a package that is only the unused second arm of a needed package's group pinned its provider. The depclean walk (`kept_at_end`) runs only when some enforced, holder-open or dropped pin rejects a version the pass merges.

## fn pin_concerns_slot
A pin is recorded on a package, not on a slot. `=cat/p-1.0` on installed
`p:1` used to mask and constrain the `p:2` merge too (#1503), and the
missed-update rows then named the other slot's consumer (#1505). When no
installed instance matches the pin, every slot is still judged.
