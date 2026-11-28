# STOP-1 (plan 02.823, S3) — the narrowed rule moves four `tests_p698` tests, because their root holds an `a10pin` consumer

Written 2026-11-28 by the S1-S4 executor. Tree left as it is (no stash, no reset).

## Rule tried (plan §0.4a)

A refusal with `tree_pin: false` withholds the provider only when `recorded_refusal_is_moot` is false:
`holder_fix` has not already named this consumer for this provider, and `holder_has_route` (no visible
version of the consumer, a rebuild of the installed one included, accepts the new provider) is `None`.
Never asks for a `||` arm. `plan_requires_move` and the user's atoms still win.

## Command

```
CARGO_TARGET_DIR=/var/tmp/823-target cargo test --release -p portage-repo
```

## Expected

Only the red tests change (`pg823_*` green; every `tests_p698` test still passing).

## Actual (verbatim)

```
test tests::tests_p698::holders_with_a_route_join_the_upgrade ... FAILED
test tests::tests_p698::p718_pubgrub_holders_name_the_provider_as_parent ... FAILED
test tests::tests_p698::p727_a_plain_request_leaves_the_provider_where_it_is ... FAILED
test tests::tests_p698::p732_every_merge_bound_pubgrub_entry_carries_its_dep_input ... FAILED
test result: FAILED. 1526 passed; 4 failed; 1 ignored; ...
assertion `left == right` failed: pubgrub: the complete plan
  left: ["dev-libs/p569prov-5.44"]
 right: ["dev-libs/p569prov-5.44", "dev-libs/p698rebuild-1", "dev-libs/p698reinst-1", "dev-libs/p698upg-2"]
```

`p703_route_less_holder_is_recorded_pubgrub` (M1's duplicate note) passes now; `pg823_*` (both), `pg791`,
`pg808`, `pg809`, `pg811`, the other `pg7*` tests pass.

## Cause (measured with a throwaway debug test, removed again)

`p698_root` (`crates/portage-repo/src/tests/tests_p698.rs:13`) installs `dev-libs/p573virt-1` recording
`=dev-libs/p569prov-5.42* dev-libs/p569prov:0/5.42=` in **every** root, also where the world does not
name it (it is there for `p703_*`). In `holders_with_a_route_join_the_upgrade` (world
`p698rebuild p698reinst p698upg`) that consumer is out of the walk, route-less and recorded-pinned:
exactly root `a10pin`. So the rule does what owner Q1 (A) asks and withholds the provider for it:

```
MERGED  ["dev-libs/p569prov-5.44"]
NOROUTE [HeldBackNoRoute { package: "p569prov", installed_version: "5.42", skipped_version: "5.44",
         holders: [("dev-libs/p573virt", "1", "=dev-libs/p569prov-5.42*")] }]
REFUSALS [p569virt-1 =dev-libs/p569prov-5.42* (tree_pin false), p573virt-1 =dev-libs/p569prov-5.42* (tree_pin false)]
```

The S0 diagnosis (`before/verdict.txt`, "cause: p698upg-1 ... has a route through p698upg-2") was only
half right: the newer-version route was one cause (fixed by the route check), the `p573virt-1` of the
shared Rust root is the other. pmtest's `r698` root has no `p573virt-1`, which is why the CLI probes of
S0.2 did not move.

Second finding, in the same output: the plan is **self-contradictory**. `tree_refusal_fix` asks for
`=dev-libs/p569prov-5.42` while `holder_fix` has already asked for the co-upgrade of the reached holders
(`=dev-libs/p698upg-2`, rebuilds of `p698rebuild`/`p698reinst`), which need 5.44. The next solve keeps
5.44, drops the holders, and still files the "not merged: 5.44" note (charter property 5: a false
message; property 1: `p698upg-1` and `p573virt-1` both left with unmet pins). The same interplay is
latent in #791's tree-pin branch (a reached holder with a route plus an unreached tree-pinned one).

## Why this is a STOP and not a fix

There is no principled narrowing that keeps these four tests as they are and still moves `a10pin`: the
consumer that moves them **is** an `a10pin` consumer. Making them pass means one of:

- (a) **Q1 (A) wins** (recommended by the charter, property 1): on pubgrub these four tests' expected
  plans change to "provider held at 5.42, `p573virt-1` named, holders not co-upgraded", and
  `tree_refusal_fix` must also retract `holder_fix`'s co-upgrade asks (`rebuild`, `atoms`, `parents`,
  `rebuilt`) for a provider it withholds, so the plan and the note agree. The default solver keeps
  upgrading there until #826. This edits expected values of existing tests: owner decision.
- (b) **The tests are about reached holders only**: move `p573virt-1` out of `p698_root` into the
  `p703_*` roots that name it. Changes no expected value but changes the tests' fixture: owner decision
  (it hides, rather than settles, what an unreached route-less holder does next to reached ones).
- (c) Narrow #823 to roots where the provider has no reached holder with a route (skip the withhold when
  `holder_fix` co-upgrades someone for that provider). Keeps the tests, but leaves `p573virt-1` broken
  in that mixed root, against Q1 (A).

## What was changed so far (uncommitted)

- portuale `crates/portage-repo/src/solver_bridge.rs`: the rule above (`tree_refusal_fix` filter, arm
  only for tree refusals, `recorded_refusal_is_moot`), doc comment; `pg773_solve` takes `rdepend`; tests
  `pg823_bridge_holds_the_provider_a_recorded_and_tree_pinned_consumer_cannot_follow` (red then green) and
  `pg823_bridge_does_not_hold_for_a_recorded_pin_a_newer_version_accepts` (guard).
- portuale `crates/portage-repo/src/resolve/feedback/mod.rs`: re-exports `holder_has_route`, `HolderRouteArgs`.
- pmtest `pytests-contract-suite/test_plan_world.py`: root `a10pin`, `test_823_*` (`default` strict-xfail
  on #826, `pubgrub` red at HEAD).
- Docs: plan §0.4a, code note `## fn tree_refusal_fix` / `## fn recorded_refusal_is_moot`. Red evidence
  `after/red.txt`. Baselines (unmodified tree): cargo workspace all green (35 result lines ok); pmtest
  suite rc 0, 5087 test cases, 0 failed/0 errors (`/var/tmp/823/logs/base-set.txt`).
