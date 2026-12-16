# How Portage breaks cycles in `_serialize_tasks`

Reference notes on how Portage orders a merge list and what it does when the
dependency graph has no leaf to merge next. Read from the installed Portage
sources (`/usr/lib/python3.14/site-packages/_emerge/`, the version the
reference host runs), 2026-12-16. Line numbers are those files and move with
every Portage release. These notes describe Portage; they are a teacher, not a
specification for portuale (see [`charter.md`](charter.md)).

Sources: `depgraph.py` (`_serialize_tasks` from line 9487,
`_gather_deps_closures` at line 137), `DepPrioritySatisfiedRange.py`,
`DepPriorityNormalRange.py`.

## 1. The idea

`_serialize_tasks` turns the dependency digraph into a list. It repeatedly
picks **leaf nodes**: packages with no remaining children, where a child edge
whose priority an `ignore_priority` predicate accepts does not count. Picked
nodes leave the graph (`mygraph.difference_update`, line 10316). The loop ends
when the graph is empty.

A predicate that ignores more edges finds leaves more easily, at the price of
merging a package before something it depends on. So the loop tries the
strictest predicate first and loosens step by step. `ignore_medium` is the
loosest predicate of each scale.

## 2. The two priority scales

Edge priority is a `DepPriority` with flags `buildtime`, `runtime`,
`runtime_post`, `runtime_slot_op`, `buildtime_slot_op`, `optional`, `satisfied`,
`cross`. Blockers use `BlockerDepPriority`, which every range predicate
refuses to ignore (`priority.__class__ is not DepPriority` gives `False`).

`DepPriorityNormalRange` (flags only, `satisfied` is not looked at):

| Index | Name | Predicate ignores |
|---|---|---|
| 0 | NONE | nothing |
| 1 | SOFT | `optional` |
| 2 | MEDIUM_SOFT = MEDIUM_POST | `optional` or `runtime_post` |
| 3 | MEDIUM | `optional`, or any non-`buildtime` edge, except a `runtime_slot_op` edge that is not `cross` |

`DepPrioritySatisfiedRange` (also looks at `satisfied`, the installed package
already meets the dependency):

| Index | Name | Predicate ignores (looser as the index grows, not strictly cumulative) |
|---|---|---|
| 0 | NONE | nothing |
| 1 | SOFT | `optional` |
| 2 | MEDIUM_POST | `optional`; satisfied `runtime_post` |
| 3 | MEDIUM_POST | `optional`; any `runtime_post` |
| 4 | MEDIUM_SOFT | `optional`; satisfied runtime (not buildtime) |
| 5 | MEDIUM_SOFT | `optional`; satisfied, unless `buildtime_slot_op` |
| 6 | MEDIUM_SOFT | `optional`; satisfied; or neither buildtime nor runtime |
| 7 | MEDIUM | the `_ignore_runtime` rule below |

`ignore_medium` is `_ignore_runtime` in both classes (it is the predicate of
the top index). In `DepPrioritySatisfiedRange`:

```
(not runtime_slot_op  or  satisfied and runtime_slot_op  or  cross)
and (satisfied or optional or not buildtime)
```

So an edge survives (is **not** ignored) when it is a build dependency not yet
satisfied, or a `runtime_slot_op` (`:=`) edge that is neither satisfied nor
`cross`.

The `ignore_medium_*` names inside each class are aliases:

| Alias | Normal range | Satisfied range |
|---|---|---|
| `ignore_medium` | `_ignore_runtime` | `_ignore_runtime` |
| `ignore_medium_soft` | `_ignore_runtime_post` | `_ignore_satisfied_buildtime_slot_op` |
| `ignore_medium_post` | `_ignore_runtime_post` | `_ignore_runtime_post` |
| `ignore_medium_post_satisifed` | (none) | `_ignore_satisfied_runtime_post` |
| `ignore_soft` | `_ignore_optional` | `_ignore_optional` |

(`satisifed` is Portage's spelling.)

## 3. The selection loop

Three iterations of loosening state, from the comment at `depgraph.py:9722`:

| Iteration | `prefer_asap` | `drop_satisfied` |
|---|---|---|
| 1 | True | False |
| 2 | False | False |
| 3 | False | True |

`prefer_asap` makes nodes in `asap_nodes` (libc and os-headers upgrades,
bug 303567; PDEPEND children found later) go first. The range for the main
loop is `DepPrioritySatisfiedRange` when `prefer_asap and asap_nodes`,
otherwise `DepPriorityNormalRange` (line 9744).

```mermaid
flowchart TD
    A[mygraph not empty] --> B{asap_nodes and prefer_asap?}
    B -- yes --> C[asap leaf at SOFT..MEDIUM_SOFT]
    B -- no --> D
    C -- found --> Z[select node]
    C -- none --> D[leaves at NONE..MEDIUM_SOFT, strictest first]
    D -- found --> Z
    D -- none --> E[cycle break, section 4]
    E -- found --> Z
    E -- none --> F[uninstall that unblocks, section 6]
    F -- found --> A
    F -- none --> G[any isolated node, get_nodes with no filter]
    G -- found --> Z
    G -- none --> H{drop_satisfied?}
    H -- no --> I[drop_satisfied = True] --> A
    H -- yes --> J[drop one blocker uninstall]
    J -- done --> A
    J -- none --> K[circular dependency error, section 7]
    Z --> L[reset prefer_asap=True, drop_satisfied=False] --> A
```

Important: the loop reaches `MEDIUM_SOFT` and never `MEDIUM` (`range(NONE, MEDIUM_SOFT + 1)`, line 9775). `ignore_medium` is used **only** by the cycle
break and by the blocker paths.

When a lower level selects several leaves at `ignore_priority is None`, with no
asap nodes and no `--tree`, all of them are taken at once. Otherwise exactly
one is taken, preferring one that has a parent (a root node removal would not
create new leaves), so as few edges as possible are ignored.

## 4. The cycle break (lines 9857-9990)

Reached when no leaf exists even at `MEDIUM_SOFT`. At that point everything
left is in a runtime-dependency cycle, or depends on one.

1. **Which ranges.** `priority_ranges` starts with `DepPriorityNormalRange`,
   then the current `priority_range`, then, if `drop_satisfied` is set,
   `DepPrioritySatisfiedRange` (lines 9911-9916). Duplicates are skipped.
2. **Mergeable pool.** For each range in that order:
   `mergeable_nodes = get_nodes(ignore_priority=range.ignore_medium)`: the
   packages that would be leaves if all runtime edges were ignored. Only build
   dependencies (unsatisfied) remain as ordering constraints.
3. **Smallest closure.** `find_smallest_cycle(mergeable_nodes, range)`:
   - Candidates are `asap_nodes` if `prefer_asap` and any exist, else the
     sorted mergeable pool.
   - For each level from `MEDIUM_POST` to `MEDIUM_SOFT` (the lowest priority
     first, "minimizes the use of installed packages to break cycles"),
     `_gather_deps_closures` computes, in one Tarjan pass, for every node
     whether `gather_deps` would succeed and the closure it would gather. A
     closure succeeds when every node reachable through edges not ignored at
     that level stays inside the mergeable pool, and none is in
     `blocked_nodes`.
   - A candidate is skipped when it has no parent or its closure failed.
   - The candidate with the smallest closure wins; the loop stops at the first
     level that yields any.
   - `blocked_nodes` is `{replacement_portage}` when the new `sys-apps/portage`
     still has non-uninstall RDEPENDs left, so it is never gathered into a
     cycle.
4. If a range found a cycle, stop trying ranges. If none did: when asap was
   preferred, `prefer_asap = False` and the iteration restarts (line 9926).
5. **Leaf in the cycle.** `cycle_digraph = mygraph.induced_subgraph(selected)`.
   If it has leaves (only possible with `prefer_asap`), one leaf is selected,
   not the whole group, so the order still honours as many edges as possible.

```mermaid
flowchart TD
    S[no leaf at MEDIUM_SOFT] --> R[ranges: Normal, current, plus Satisfied if drop_satisfied]
    R --> P[mergeable = leaves ignoring ignore_medium]
    P --> Q{mergeable empty?}
    Q -- yes --> NR[next range]
    Q -- no --> L1[level MEDIUM_POST]
    L1 --> T[Tarjan: closure of each candidate]
    T --> M{any ok candidate with a parent?}
    M -- yes --> W[pick smallest closure]
    M -- no --> L2[next level up to MEDIUM_SOFT]
    L2 --> T
    L2 -- levels exhausted --> NR
    NR -- ranges exhausted --> X[nothing: back to the main loop]
    W --> Y[selected group + cycle_digraph]
```

## 5. After a cycle is selected

Two refinements run on `selected_nodes`:

**PDEPEND asap (lines 9962-9989).** If `ignore_priority is not None`, for each
selected node the children reached only through `runtime_post` edges that are
not satisfied by an installed package are appended to `asap_nodes` ("merge
PDEPEND asap for bug #180045"). That makes the neglected PDEPEND merge
immediately after the cycle, not wherever the sort would drop it.

**Ordering inside a multi-node group (lines 9991-10026).** The group is a set,
and nodes must still be put in a sequence. Starting from `cycle_digraph`:

1. Build the list of all predicates of both scales, strictest first (Normal
   indices 1..3, then Satisfied indices 1..7; the `None` entries are dropped).
2. Take the leaves under the first predicate that has any, so as few edges as
   possible are ignored. If none do, take the last node in `cycle_digraph.order`.
3. Prefer installed leaves (bug 917259: do not merge something too early).
4. Remove **one** leaf, append it to the result, repeat until empty.

The comment states the intended ranking: runtime < buildtime < buildtime
slot operator.

```mermaid
flowchart LR
    A[group of N nodes] --> B[for each predicate, strict to loose]
    B --> C{leaves in cycle_digraph?}
    C -- yes --> D[prefer installed leaves]
    C -- no --> B
    D --> E[remove leaves 0, append to result]
    E --> F{digraph empty?}
    F -- no --> B
    F -- yes --> G[ordered result]
```

## 6. Blockers and uninstalls

If no cycle was found and `myblocker_uninstalls` is not empty (lines
10030-10270), Portage looks for an **uninstall** that unblocks the graph:

- `priority_range` is set from `drop_satisfied`; the mergeable pool is
  `get_nodes(ignore_priority=ignore_uninst_or_med)`, which also ignores
  `BlockerDepPriority`.
- Tasks are skipped when already scheduled, when the package is in the graph,
  when `forbid_overlap` hits the running root, when it would uninstall the only
  suitable runtime dependency of `sys-apps/portage`, when it is in `@system`
  (with `implicit_system_deps`) or, without `--complete-graph`, in `@world`
  without a replacement.
- A candidate must produce a leaf: its parents' other children (under
  `ignore_medium_soft`) must be gatherable. The candidate with the fewest
  `parent_deps` wins; `min_parent_deps == 1` ends the search at once.
- The chosen uninstall is moved after its blocking packages: edges are
  reversed, and the uninstall is also tied to merge nodes that take the same
  slot. State is reset (`prefer_asap = True`, `drop_satisfied = False`) and the
  loop continues.

## 7. Giving up

If no leaf exists even then, `drop_satisfied` is turned on (once, line 10308)
and the whole selection runs again. If that fails too, one remaining blocker
uninstall is dropped from the graph ("the blocker will still be counted as an
unresolved conflict", line 10318). Only after that:

- `_circular_deps_for_display = mygraph`.
- With backtracking allowed, the cycles under `ignore_medium_soft` are recorded
  in `backtrack_infos["config"]["circular_dependency"]`. If a node was already
  recorded (an `unsolved_cycle`) or backtracking is off, `_skip_restart` is set;
  otherwise `_need_restart` is set so the resolver backtracks and tries again.
- `_unknown_internal_error()` is raised.

```mermaid
stateDiagram-v2
    [*] --> Iter1
    Iter1: prefer_asap=True, drop_satisfied=False
    Iter2: prefer_asap=False, drop_satisfied=False
    Iter3: prefer_asap=False, drop_satisfied=True
    Iter1 --> Iter2: nothing selected, asap tried
    Iter2 --> Iter3: nothing selected
    Iter3 --> DropUninstall: nothing selected
    DropUninstall --> Iter1: an uninstall was dropped
    DropUninstall --> Circular: no uninstall left
    Iter1 --> [*]: node(s) selected, reset to Iter1
    Circular --> Restart: backtracking allowed, new cycle
    Circular --> Abort: unsolved or backtracking off
```

## 8. What `ignore_medium` means for this path

`ignore_medium` is the loosest edge filter, used only to decide **which
packages may be gathered into a cycle**. Everything that remains non-ignorable
is an unsatisfied build dependency (or an unsatisfied `:=` runtime edge). So a
cycle made of RDEPEND edges is merged as a group, picked by smallest closure,
then sequenced inside the group with the strictest predicate that leaves a
leaf. A cycle that contains an unsatisfied build dependency cannot be made of
mergeable nodes and ends in section 7.

## 9. Other uses of `ignore_medium`

- `depgraph.py:5742`: with `--buildpkgonly`, the graph minus `nomerge` nodes
  must satisfy `hasallzeros(ignore_priority=DepPrioritySatisfiedRange.ignore_medium)`,
  otherwise `_buildpkgonly_deps_unsatisfied` is set.
- `depgraph.py:9920`: the cycle break (section 4).
- `depgraph.py:9697`: `ignore_uninst_or_med` (section 6).

## 10. Corrections to an earlier explanation

An answer given earlier in the same session said that `ignore_medium` is used
by `_complete_graph` at line 5742, and that `DepPriorityNormalRange.ignore_medium`
does not consider `satisfied` while the Satisfied one does. After reading the
source: line 5742 is the `--buildpkgonly` check, not `_complete_graph`. The
Normal range really has no `satisfied` test, but it differs from the Satisfied
one more than that: it ignores every non-`buildtime` edge except a
non-`cross` `runtime_slot_op` one. The blocker path uses `ignore_uninst_or_med`
(line 10037); the cycle break uses `ignore_medium` directly (line 9920).

## 11. Notes for portuale

Merge order inside a cycle is a heuristic (smallest closure, then the strictest
leaf), not a property of the dependencies. Any order that keeps every
unsatisfied build dependency before its parent is consistent with the PMS; the
charter decides whether portuale needs Portage's exact choice.

See also: [`world-check-and-plan.md`](world-check-and-plan.md),
[`state-machines.md`](state-machines.md) (resolver pass),
[`diagrams/`](diagrams/).
