---
name: portuale-resolver
description: Use when changing or debugging dependency resolution in portuale — merge order, backtracking, slot operators, virtuals, USE deps, blockers, @world updates, demotion and seeds, post-skip re-resolution, the pubgrub bridge, or a merge list that differs from Portage's.
---

# The resolver

Two engines, one contract: the **default walk**, whose output order is
`topological_merge_order`, and **`--solver=pubgrub`**, bridged to external
crates through `solver_bridge.rs`. Both are judged against the charter's
properties: every kept package has its dependencies, no blocker or
`REQUIRED_USE` is violated, no slot holds two packages, build dependencies come
before the package that needs them, and each package ends as new as the others
allow. Portage's merge list is the comparison, not the target: a different set
or order is a defect only if one of those properties fails. A difference that
is understood is recorded in the bed's `known-divergences.yaml` (a portuale
bug is fixed, never listed).

## Merge order is not a topological sort

This is the single most expensive misunderstanding in this area. Portage's
order comes from `_emerge/depgraph.py::_serialize_tasks`, which:

1. builds a `digraph` with a **dependency priority per edge**
   (`DepPriority`, `DepPriorityNormalRange`, `DepPrioritySatisfiedRange`);
2. decides leaf-ness while progressively **relaxing** which dependency kinds
   still constrain;
3. applies an **order bias** on nodes (`_merge_order_bias`);
4. has a special `asap_nodes` path;
5. on a cycle, does not topological-sort — it **selects** a cycle by a
   specific policy.

Two implementations can therefore produce the same graph and different orders,
both legal. The previous Kahn walk with a discovery-rank tie-break reproduced
the *set* and not the order — that history is why `merge_order.rs` exists.

Any change here is judged by **traces**, not by reading: capture the walk with
`PORTUALE_BT_TRACE=1`. For a refactor, diff before against after (it must be
empty). To learn why a list differs from Portage's, diff against Portage's
`--debug` (`pd.out`) and name the pass that differs, then judge the difference
by the charter — is the order legal, is every package the newest that fits —
not by equality. Order legality and dependency satisfaction are checked
without a reference by `health_checker.py`; run it on the plan
(`portuale-health-checks`).

## The dominant bug family: the silent drop

Roughly 40 core issues, ~285 visited and deduplicated
(`LLM/recurring-issues.md`). The shape is always the same: a real dependency is
treated as "not a dependency" — no entry, no `NoVisibleCandidate`, no warning.

The choke points were `resolve/pass/prepare_atom.rs` (an unparsable atom ended
the walk of that dependency), `resolve/queue.rs` (`enqueue_flat_deps`: enqueue
everything, drop on pop) and the unparsed-token handling in
`crates/portage-repo/src/globals.rs`.

**This family is now guarded by a program** (backlog #492), and the guard is the
rule to follow:

- A new dependency-token parse uses `portage_repo::parse_dep_atom(token,
  "<site>")`, which **counts** every unparsable token per site; counting is
  always on, debug builds also name the token on stderr.
- Where skipping is intended, keep `portage_dep::parse_atom` and add
  `// drop-ok: <reason>` on the same or the previous line. The source lint
  `every_dep_atom_parse_is_counted_or_justified`
  (`crates/portage-repo/src/tests/dep_drop_lint.rs`) fails otherwise.
- `PORTUALE_REPORT_UNPARSED_DEP_TOKENS=1` prints the total and the per-site
  counts; the L0 bed and the contract suite assert that total is zero
  (`check_unparsed_dep_tokens` in `output_invariants.py`).

The invariant for every fix is **never silently wrong**
(`LLM/code-notes/portage-use-reduce/lib.md:77,113`; charter properties 1 and
5). A dependency portuale cannot honour must produce a visible outcome — an
entry, a candidate, or a message that names the cause and an action — not
silence. Prefer extending a guard like the one above over adding a one-off fix.

## The second family: a scope cut whose doc outlived it

A v1 cut is documented, later closed, and its paragraph stays frozen because the
record is append-only (`LLM/recurring-issues.md` §2). Before treating a
"documented cut" as current, check the backlog entry it points at.

## Lessons from fixed resolver bugs

- **Port a dump, then the algorithm.** `emerge -p --debug` prints Portage's whole
  digraph (nodes, edges, priorities) right before `_serialize_tasks`.
  `PORTUALE_DEBUG_MERGE_GRAPH=1` prints portuale's in the same `NODE`/`EDGE` shape.
  Run the port on Portage's own graph first: that separates a wrong schedule from
  a wrong graph; then diff nodes, edges, priorities, order.
- **The merge-order graph needs installed nodes too.** Portage's graph carries each
  installed node's full recorded dependency tree, so a shallow installed subtree
  clears before a deep one. Build it from the VDB `*DEPEND` (forward closure,
  synthetic `AlreadyInstalled` nodes dropped from the output), gated on the plan
  having a reinstall, upgrade, downgrade or new slot.
- **`||` prefers what is installed.** An alternative whose package is installed
  ranks above an available one, above an unsatisfiable one (Portage's
  `preferred_installed`); first-listed-wins hit a broken `REQUIRED_USE`.
- **Installed pins apply only to reachable consumers.** A reverse-dependency pin
  from an installed package counts only if that package is reachable from
  `@world`, `@selected` or `@system` over the installed graph, or is in the plan
  (`ResolveCtx::slot_op_reachable`).
- **Profile masks fold in profile-chain order**, never re-sorted by atom
  specificity (a child's bare `-flag` must cancel a parent's versioned mask).
- **A fail-fast replay under `=n` is pass 1 only**, and replays only unconditional
  `[flag]`/`[-flag]` use-deps; replaying conditional ones gave a false contradiction
 . A fixture meant to stay silent needs a plain upgrade in the target, or
  Portage's complete mode stays off.

## Mechanisms you will meet

| Mechanism | What to know |
|---|---|
| **Slot operators** (`:0=`, `:*`) | the rebuilt operator form and its bare form are different pins; a skip-block pin must render both |
| **Virtuals** | `virtual` expansion is per **version**, not per atom; nested and USE-conditional arms each change the shape |
| **Demoters** | a demotion is recorded at commit time; a *novel higher-in-slot demoter* selected after the skip is invisible to the commit-time void (#652) |
| **Seeds and skips** | `seed_queue` skip-if-demoter-masked; `select_expansion_arms` with `keep_demoted` |
| **Post-skip re-resolution** | the graph is re-resolved after a skip; the recheck gate (#655, #656) is what stops a void from re-firing |
| **Backtracking** | `backtrack: N/M` is part of the report |
| **`@world`** | a world update is a different entry path; `--update`, `--deep`, `--changed-deps` change which parameters the walk sees |
| **`package.provided`** | provides an atom with no package; the drop there is the classic silent failure |
| **Pubgrub bridge** | over-merge in the bridge, not the engine: bare targets became every slot, installed packages expanded as if `--deep`, build deps dropped, no `R` displayed |

## Decisions that bind every solver

- **Co-upgrade of slot-operator holders.** When a package such as `dev-lang/perl`
  moves to a new sub-slot, every installed package that depends on the old one
  with `:=` (`dev-lang/perl:0/5.42=`) is upgraded or rebuilt in the same plan if it
  would then depend on the new one (`:0/5.44=`). Withhold the update only when
  some holder has no route to the new version. The computation is **shared** by
  the default, pubgrub and resolvo solvers; do not implement it in one and copy
  it. Reuse `rev_dep_pin_holdable` (`resolve/rev_dep.rs`) and `resolve/withhold.rs`.
  The default solver stops matching Portage's `R` plus skipped-update block here:
  log it in `LLM/portage-quirks.md`, review pins and corpus (owner, 2026-11-10).
- **The end state is consistent; a conflict means a hold** (charter, property 1).
  A note excuses it only for what `--depclean` would remove.

## Parameter plumbing

`_emerge/create_depgraph_params.py` is where CLI flags become resolver
parameters; portuale's counterpart is the `--update`/`--deep`/bdeps parameter
set. `--usepkg` is special: Portage's `bdeps=auto` keys on the **presence** of
the flag, so `--usepkg=n` still counts.

## Traps

- **Unifying two serializers by deletion.** Flat output and `--tree` use
  different logic (greedy leaf pop is off in tree). Never unify their
  predicates by removing code.
- **A memo key that misses a field** reads through to a stale result: the key
  must hash everything the body reads, including fields reached via helpers.
- **`Ok(None)` and "not configured" are different states.** Any reader that
  distinguishes them must be audited the same way when a synthetic base layer
  is introduced.
- **A heal that fires where Portage aborts** is a difference that needs a
  reason. It is acceptable only if the resulting plan satisfies the charter
  properties; do not assume it is a fix, and do not assume it is a bug.
- **Backtrack count is deliberately unasserted** (#572 precedent) — do not pin
  it.
- **Order changes without a trace diff** hide in "no output change" claims.

## Where to look

| Question | Source |
|---|---|
| The recurring families, with line citations | `LLM/recurring-issues.md` |
| The pubgrub bridge | `crates/portage-repo/src/solver_bridge.rs`, `LLM/code-notes/portage-repo/solver_bridge.md`, backlog #34 |
| Merge order | `crates/portage-repo/src/merge_order/`, `LLM/code-notes/portage-repo/merge_order/` |
| Per-mechanism notes (demoters, seeds, post-skip) | `LLM/code-notes/portage-repo/resolve/` |
| What Portage does, exact lines | skill `portage-source-map` |

## History

See `LLM/ARCHIVE.md` and `LLM/backlog-tasks.md`.
