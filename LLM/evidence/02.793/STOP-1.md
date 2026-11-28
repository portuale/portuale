# STOP-1 (plan 02.793): M1 moves tests beyond S0.3's lists and, on pubgrub, produces plan entries the output invariants reject

Rule: STOP-1, "after S2 a test, probe, corpus cell or L0 probe moves beyond S0.3's lists".
Executor: S1 and S2 done up to the green build; S2 "Verify" not finished, S3/S4 not started.

## What was done before the stop

- S1 baselines (unmodified tree `6070724f`): `before/cargo.txt` (workspace green), `before/suite-result-set.txt`
  (one failing test: `test_portuale.py::test_mrg_remote_unreachable_client_is_exit_1`, environmental, present on the baseline).
- Red: `after/red.txt` (Rust: `stale_pin_recorded_or_with_an_arm_off_the_provider_holds_nothing_back` fails by assertion,
  the other two pass), `after/red-pmtest.txt` (25 failed, 9 passed).
- Green: M1 written exactly as the plan (only `held_back` and its caller changed); `cargo fmt`, `cargo build --release` fine.
  The three new Rust tests pass.
- Whole contract suite run on the green binary: `after/suite-failures-intermediate.txt`.

## What moved beyond the plan's lists (suite, by name, against the baseline)

Not in S0's `-k` filter, so not measured by S0:

- `test_emerge_pretend_contract.py::test_580_t2_built_atom_conflicts_with_the_update` (pins Portage 3.0.83: `N p589bpull-1` + skip row;
  now `U p589bprov-5.44, N p589bcore-1.0, rR p589bvirt-1, N p589bpull-2`, backtrack 2/20; the plan is healthy)
- `test_698_holders_that_can_follow_an_upgrade_join_it[portage|pubgrub]`, `test_727_a_plain_request_leaves_the_provider_where_it_is[portage|pubgrub]`
  (shared-VDB effect: `p569core-1.0` and `p569virt-1` join the plan; expected, like the Rust `tests_p698` ones)
- `test_718_pubgrub_holders_name_the_provider_as_parent`
- `test_727_a_kept_provider_picks_the_virtual_that_accepts_it[pubgrub]` and `test_736_a_held_provider_nobody_depends_on_is_not_a_plan_entry[pubgrub]`
- `test_output_invariants.py::test_contract_cases_satisfy_output_invariants` (CASES `#765`, pubgrub)

## Why this is a stop, not a pin update

Two of them are not shared-VDB bookkeeping but a wrong plan on **pubgrub**:

1. `emerge --solver=pubgrub dev-libs/p727top2` on root `r698` (provider held at 5.42 by the world holders):
   baseline `N p727virt-1, N p727top2-1`; with M1 the plan gains `N dev-libs/p569core-1.0` for nothing: the provider does not move,
   `p569virt-1` is not rebuilt, nothing needs `p569core`. Same in Rust `tests_p698::p730_a_kept_provider_picks_the_virtual_that_accepts_it`
   (pubgrub only) and pmtest `test_727_a_kept_provider_...[pubgrub]`, `test_736_...[pubgrub]` (an entry with `requested:false`, `required_by:[]`).
   Cause (read): `tree_refusal_fix` (`solver_bridge.rs`, `fn tree_refusal_fix`) asks for the `||` arm after a tree-pin refusal of
   a provider move; when a later round withholds the move (`holder_fix`), the arm ask stays and `p569core-1.0` stays in the plan.
   Before M1 the recorded refusal fired first and never reached `tree_refusal_fix`.
2. The pubgrub JSON entry for the rebuilt `p569virt-1` carries `required_by: []` and `requested: false`
   (`before/witness-m1.txt`, pubgrub runs), so `test_output_invariants` fails on CASES `#765`
   ("not requested and required_by is empty", "unreachable from the seeds", for `p569virt` and `p569core`). S0 did not run that test.

Updating these pins would enshrine a spurious package and an invariant violation. The owner's Q1 (A) condition was
"repaired on both solvers"; the repair on pubgrub is there for `prov` but the plan is wrong in these other shapes.

## Cargo, for reference (portage-repo, M1 applied)

Same seven failures as S0. Updated and now passing: `resolve_reports_a_stale_binding_the_plan_cannot_repair` (now uses a plain-pin
witness `p698reinst-1`), `t2_swap_slotop_follows_through_the_or_arm` (renamed, pins the healthy plan: provider 5.44, core, newest puller, 1 restart),
`consumer_pin_conflict_waits_for_a_missing_dependency` (4/20 instead of Portage's 3/20, rows and warnings unchanged).
Still red and NOT updated: `tests_p698::{holders_with_a_route_join_the_upgrade, p727_a_plain_request_leaves_the_provider_where_it_is,
p728_a_rebuilt_package_moves_to_its_best_visible_version}` (plain shared-VDB effect, would be `+p569core-1.0, +p569virt-1`) and
`p730_a_kept_provider_picks_the_virtual_that_accepts_it` (pubgrub: spurious `p569core-1.0`, see 1).

## Tree state left as is (nothing committed, no stash/reset)

portuale: `crates/portage-repo/src/slot_operator/rebuild_scan.rs` (M1), `src/tests/{rebuild_scan,tests_consumer_or_view,tests_consumer_pin_conflict}.rs`,
`LLM/code-notes/portage-repo/tests/tests_consumer_or_view.md`, `LLM/evidence/02.793/{STOP-1.md,after/}`, `before/{cargo.txt,suite-result-set.txt}`.
pmtest: `test_plan_world.py` (766 pins, new `test_793_*`), `test_emerge_pretend_contract.py` (761/765 on a `p698reinst-1` witness root, a docstring reference).
