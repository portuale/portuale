# Scope backlog

> Paths and identifiers written before 2026-10-10 may predate the #336 refactor: see [`renames.tsv`](renames.tsv).

What Portage does that portuale doesn't yet, the standing non-goals,
and what is deliberately cut.

> Charter wins (2026-11-07, `docs/charter.md`): expected behaviour
> comes from the PMS, EAPIs, Devmanual, the five health properties,
> owner decides where silent. Portage output (differential beds in
> sibling `pmtest`, host `emerge`, upstream
> `lib/portage/tests/resolver/`) is comparison/hint only. A difference
> from Portage alone opens no entry — an OPEN entry needs user-worse-off
> (wrong set, illegal order, misleading message) or a charter-property
> violation. Portage bugs are never copied; accepted non-bugs go in
> `known-divergences.yaml`.

The second Python copy of the resolver
(`python/emerge_pretend_reference.py`) was **removed 2026-09-15**
([`history/second_python_copy_removal.md`](history/second_python_copy_removal.md)); its
checks were replaced by output invariants, determinism runs, a
tree-wide primitive differential and a harvested corpus. Entries below
that say "dual-language" / "Rust==Python" / "oracle-grounded" /
"byte-identical" record how a slice shipped when Portage was the oracle.
If the entry is DONE/CLOSED, leave the wording — history, not rewritten.
Only OPEN entries must pass the charter test above.

`what-this-proves.md` is the authoritative record of what has shipped;
`git log` is the slice history. Re-verify any entry here against both
before trusting it.

> **Compaction passes:** 2026-08-31, 2026-09-03, 2026-09-05, **2026-09-10**
> (this one: collapsed the B/C/D/E "complete" narrative, reframed Part 4,
> added §I test-bed and the `--solver=` real-tree findings). Pre-pass
> snapshots in `history/scope-backlog-<date>.md`, which carry the fuller
> per-cut investigation trail; `git log` has the same per-commit.

---

## Part 1 — shipped (capability index)

The `emerge` / `ebuild` loop is real and live — it resolves, builds,
merges, and unmerges real Gentoo packages (verified end to end against a
real tree in the differential bed). At a capability level:

- **`--pretend` resolution** — the full atom / slot / sub-slot / USE-dep
  grammar; `||` groups; every `*DEPEND` key; the `--update` / `--deep` /
  `--newuse` / `--changed-*` / `--with-*` / `--exclude` / `--newrepo`
  selection family; every `package.*` file, repo-scoped across main + overlays;
  the whole `USE_ORDER` chain; `USE_EXPAND`; `REQUIRED_USE`; keyword /
  license / PROPERTIES / RESTRICT masking; slot-operator rebuild edges;
  blocker + slot-conflict detection; a `'backtrack` retry loop
  (reconciles solvable slot conflicts, masks unsolvable ones via
  `runtime_pkg_mask`, drives the full `--autounmask*` read-only family and
  both `||`-preference feedback paths); the full `resolver/output.py`
  bracket layout + colour + counters + `--tree` / `--columns`; bare
  command-line names; `--json` provenance trace; `--pretend --debug`
  resolver trace; alternate `--solver=pubgrub` backend (see §J).
- **Real ebuild phase execution** — the full `pkg_pretend → … → install`
  chain via an embedded `brush` (default `bash`) over unmodified
  `bin/*.sh`; real eclass `inherit()`; real `SRC_URI` fetch (Manifest
  digests, `mirror://`, `RESTRICT`, resume).
- **Real filesystem mutation** — `ebuild <file>` merge / unmerge / qmerge
  / package / config / info / prerm / postrm; real `CONFIG_PROTECT`,
  `collision-protect` / `protect-owned`, preserve-libs (full `LinkageMap`,
  merge **and** unmerge), `env_update()` / `ldconfig`, fifo/device
  `CONTENTS` nodes, `os.lchown` / `os.chown` preservation.
- **Non-`--pretend` `emerge`** — `emerge <atom>` source build+merge
  (New / Upgrade / Downgrade / Reinstall, in-place same-slot replace);
  `--getbinpkg[only]` remote download+merge; `--buildpkg[only]`;
  `FEATURES=buildpkg`; `--keep-going`; `emerge -jN` parallel scheduler +
  `--load-average` + build-log capture + `--quiet-build`; `--resume` /
  `--skipfirst` (mtimedb); `--ask` / `CLEAN_DELAY`; world / world_sets
  recording; `@world` / `@selected` / `@installed` / `@set`; `-C` /
  `--depclean` / `--prune` / `--config` / `--deselect` real removal;
  `FEATURES=unmerge-backup` quickpkg; gpkg `.sig` signing/verification.
- **Whole-`emerge` actions** — `--info` (byte-exact vs live, incl.
  config-layer stack), `--regen`, `--check-news`, `--search` /
  ambiguous-name, `package.provided`.
- **Installed-package database backends (#305)** — the VDB behind one
  `InstalledDb` interface with `files` (the historic tree, default),
  `sqlite` and `redb` backends; `mrg --vdb-backend=` selects one (merge,
  unmerge, `--pretend`, ebuild-phase `has_version` / `best_version` via
  the native `portuale portageq`); `portuale vdb convert / verify /
  status / sweep / rebuild-index / import-stores`; a FUSE view (`portuale
  vdb mount`) that eix / q* / equery / real `emerge -p` read unchanged,
  and with `--rw` (#317) real `emerge` / `ebuild` merge into.
  `emerge` itself stays on `files`.
- **Infra** — musl static build; edition 2024; the `err-*` per-crate
  error model; `mrg` applet (clap over the emerge codepath) + the
  `mrg-director` eight-slot contract layer; the `TEST/` L0 + L1
  differential test beds.

---

## Part 2 — genuinely still open


### A. Resolver

Every *forward-pass* resolver feature is shipped, and the `'backtrack`
retry loop (real `_emerge/resolver/backtracking.py` shape) reconciles a
**solvable** slot conflict, masks a version to resolve an **unsolvable**
one via real `runtime_pkg_mask`, drives the full `--autounmask*` in-loop
family, the slot-operator-rebuild sub-slot cascade, and both real
`||`-preference feedback paths — see Part 1 and `what-this-proves.md`
for the cited detail. What remains is architectural — a single-pass BFS
can't grow into these incrementally:

- **"Backtracking exhausted" diagnostics** — *narrower than it looks:*
  the `--backtrack=30` advisory-hint gating already ships; real's
  remaining signal is the `Dependency resolution took X s (backtrack:
  N/M).` report line, whose timing is non-deterministic (a deliberate
  cut — portuale is a deterministic tool).
- **Masked-dependency abort parity** — the *disclosure* half shipped
  2026-09-10 (a dependency atom matching masked-only ebuilds reports
  real's "All ebuilds … have been masked" block plus its
  `(dependency required by …)` chain instead of the bare
  `!!! no visible ebuild` line; see `what-this-proves.md`). The *abort*
  half **shipped 2026-09-11** with backlog #19 (Slices 1–5): real's
  abandon (no merge list, exit 1) is ported dual-language behind
  `PORTUALE_ABORT_PATH` (`=0` keeps the legacy report-don't-enforce
  list + exit 0); `dev-libs/abort-masked-{mid,last}` + `maskneedpkg` /
  `kwneedpkg` pin it.
- **Slot-collision notice's remaining cuts** — `pkg_use_display` for a
  package with non-default USE **shipped 2026-09-05**: every instance
  header and every shown parent line now carries that package's own
  `pkg_use_display(pkg, modified_use=…)` (`USE="…"` + `USE_EXPAND`
  groups, every IUSE flag, enabled-first, `( )`-wrapped for force/mask),
  via a new per-instance/per-parent `use_display` on `SlotConflict`
  (`what-this-proves.md`'s "slot-collision notice `pkg_use_display`"
  entry).   The `use` reason keys have since **shipped observably**
  (`dev-libs/slotusegroup` fixture: unconditional `[y]` before violated
  `[x]`, `^` spans, no color; see `what-this-proves.md`): classification,
  display selection, unconditional-first ordering, and USE-token markers
  all work dual-language, byte-identical. The `need_rebuild` trailer code
  is also landed but still dormant (no fixture can trigger it yet). Still
  cut or blocked:
  - operator/USE-token colorization **shipped (Tier 1, decided)** --
    with one deliberate divergence: real `highlight_violations` wraps
    the violated spans in red and then marks the *pre-color* indices,
    so its `^` line drifts (genuine upstream bug, and real's own red
    varies by terminal colormap, so byte-parity with the drift is
    unachievable anyway); portuale wraps the same spans but marks the
    displayed string, so color and carets agree (see
    `history/scope-backlog-2026-09-05.md` for the original analysis and
    `what-this-proves.md` for the decision);
  - the `soname` reason key -- **unreachable, not merely unimplemented**:
    `portage-dep` cannot parse soname atoms and dep flattening drops
    unparseable tokens, so no soname parent atom can ever reach the
    collision renderer (a deliberate non-gap, not a cut);
  - the `need_rebuild` fixture (dormant by construction since #27 S2
    removed the built-`:=` append -- the vdb walk it was blocked on had
    shipped as 025 A4; renderer/recording stay, see backlog #27);
  - **resolver substrate, shipped or scoped** (all verified live against
    real portage): slot-reuse USE re-verification **shipped** (a
    `>=T-1.0[x]` parent no longer silently reuses a resolved x-off
    instance -- it pulls a second instance and reports the conflict;
    the backtrack solvability pre-check is USE-aware too); conflict
    records merge per (slot, existing, current) triple (real keeps one
    handler per slot); puller filing is USE-aware and subslot-carrying
    (built-`:=` parents no longer vanish);
    `--dynamic-deps=n` **switches correctly** (verified live
    2026-09-12: both languages walk the vdb snapshot; the old "walk
    source disagrees" claim was false). The real gap is the *default*:
    real's `FakeVartree._apply_dynamic_deps` overlays the live ebuild
    deps **plus** the vdb's built `:=` atoms, portuale drops the
     append, and `GraphEntry::deps` for an installed entry still reads
     the ebuild under `=n`; installed-parent atoms are recorded in
     `slot_pullers` only from live-token pullers since #27 S2 (025 A4
     shipped the recording; the built-`:=` append that would feed it is
     gone), which is the actual `need_rebuild`
     blocker (see `docs/history/025-tier2-closeout.deepseek.md`);
    literal bound `:=` atoms in ebuilds -- **investigated (Tier 1),
    premise contradicted, not a gap**: no "improper context for
    slot-operator built atom syntax" masking exists in the vendored
    checkout, site-packages 3.0.82.2, PyPI 3.0.82.2, or upstream main
    -- all parse `:slot/sub=` and match it structurally, exactly like
    `portage-dep` already does (see `what-this-proves.md`).
  - instance display order (resolved-first vs real's arbitrary
    set-iteration order -- pre-existing, no semantic content).
- **Circular-dep's remaining cuts** — full elementary-cycle enumeration /
  `large_cycle_count` **shipped 2026-09-10** (`merge_order.rs` ports of
  `digraph.get_cycles` + `_prepare_reduced_merge_list` over the
  scheduling graph, dual-language: `> 3` records fire the "lot of
  cycles" trailer with suggestions, and the cycle members re-display as
  their own flat list between the merge list and the error block;
  `dev-libs/cyc4a`–`cyc4d` four-ring fixture, verified live against real
  3.0.82.2; see `what-this-proves.md`). The partial flat list +
  cumulative counters **shipped 2026-09-11** with backlog #19 (Slices
  1–5): an unserializable cycle renders the stuck remainder as the only
  list (flat lines, unique-package counters) with the circular block +
  suggestions + `large_cycle_count` trailer after it; a masked/unsat
  abort in the same graph suppresses the circular block (walk died
  before serialization — oracle `abort-masked-cycle`); an autounmask
  coincidence prints circular-then-USE (real `display_problems` order).
  `--cycle-break=y` **shipped in the 3.0.84 port**: a cycle that cannot be
  solved by `||` preferences, an older version or a permanent USE change
  is broken by a transient reduced-USE build (`resolve/cycle_break.rs`),
  with the hint in the circular report and JSON `cycle_break` field, and
  the autounmask note; the automatic single-flag bootstrap remains for a
  plain resolve (charter 2a).
  Still cut: the tree *nesting* (`[nomerge]` marking, node duplication
  -- portuale's tree model dedups by design; row-counted `Total:` goes
  with it), and backtrack-masking members out of the cycle.
  The *conditional* `followup_change` grandparent
  variant has a fixture now (`dev-libs/fucyclea`/`fucycleb`/`fucyclec`,
  see `what-this-proves.md`); the *hard*-clash case has had one since
  2026-09-05.
- **`emerge --pretend --debug`: real's resolver trace — shipped
  2026-09-07.** All six stages plus the header/cycle dumps, dual-language
  (`portage-repo/src/resolver_trace.rs` + the `emerge_pretend_reference.py`
  mirror), on real's own stdout/stderr split: `Arg:`/`Atom:`, the
  per-atom `ebuild:`/`installed:` candidate list, the per-package
  `Parent:`/`Depstring:`/`Priority:`/`Candidates:` / `Child:`/`Parent
  Dep:` / `Virtual Parent:` / `Exiting...` narration, the `forced
  reinstall atoms:` / `slot operator dependencies:` / `forced rebuilds:`
  summaries, and the `\ndigraph:\n\n` + `debug_print()` merge-digraph
  dump + `runtime cycle digraph` dumps. Deliberate divergences (goal is
  duplicated info, not a byte-copy of real; contract pins Rust==Python):
  plain-text node labels, portuale's post-prune closure + pseudo-arg
  nodes as the node set, BFS-ordered narration (successful pass only),
  ebuild+installed candidates only, `abi_rebuilds`-only slot-op dump.
  See [`history/emerge-pretend-debug.md`](history/emerge-pretend-debug.md) and
  `what-this-proves.md`.
- **Merge-list order, remaining cuts.** The `_serialize_tasks` port
  itself shipped 2026-09-06 (`portage-repo/src/merge_order.rs`): a typed
  `DepPriority` digraph, the `DepPriorityNormalRange`/
  `DepPrioritySatisfiedRange` `ignore_priority` ladder, `_merge_order_bias`
  + `_find_deep_system_runtime_deps`, `find_smallest_cycle`/`gather_deps`,
  `asap_nodes` (`PDEPEND` promotion), and real's own
  `_dep_disjunctive_stack` deferral of `||`/`virtual` deps. Verified
  live against real portage: `net-libs/rest` 15/15, `sys-devel/gcc`
  14/14, `app-crypt/gnupg` 14/14 exact-position. The `asap_nodes`
  *libc-first* seeding (real merges the `virtual/libc` / `virtual/os-headers`
  provider asap, bug #303567 / #328317) **shipped 2026-09-07**
  (`merge_order::seed_toolchain_asap`: the graphed `virtual/libc` /
  `virtual/os-headers` entry's `RDEPEND` providers seed `asap_nodes`
  before the selection loop, os-headers first). `--implicit-system-deps=n`
  **shipped** (the `_merge_order_bias` early return, threaded
  CLI → `ResolveRequest` → `serialize_merge_order` on both sides; see
  `what-this-proves.md`). The `_FrontierDigraph` perf layer **shipped
  2026-09-10** (`merge_order.rs::SerializeFrontier`: per-node/per-filter
  surviving-child counts + per-filter ready heaps, wired into the hot
  leaf queries, `PORTAGE_SERIALIZE_FRONTIER_DISABLE` falling back to
  plain scans; pure perf, no behaviour change -- see
  `what-this-proves.md` for the numbers). Blocker/uninstall
   interleaving shipped 2026-09-17 (backlog #72 B0b–B5: `[uninstall]`
   merge-list rows are modelled, rendered inline, counted in `Total:`,
   and carried in `--json`). #68 (2026-09-16) closed the blocker
   *classification*, exit code and the host `@world` abort.
- **`_complete_graph` as graph *nodes*.** Its reverse-dependency
  **atoms** shipped 2026-09-07 (`reverse_dependency_constraints` — a vdb
  reverse scan fed into the `'backtrack` loop's `slot_constraints`,
  closing the `media-libs/libdisplay-info` membership divergence; see
  `what-this-proves.md`). **Shipped 2026-09-10** the rest of what the
  nodes observably do: pins jointly unsatisfiable with the hard pullers
  are *dropped* instead of enforced (explicit versioned requests and
  hard dependency requirements merge anyway), and the dropped pins
  build residual conflict records pairing the merge instance against
  the installed instance (highest installed version matching the pin)
  with installed consumers as `installed in '<root>'` parents --
  verified live against real 3.0.82.2 on three probe shapes (explicit
  pin, hard-dep pin, needer/othermod triangle) and pinned
  dual-language (`paired`/`keeper`/`needer`/`othermod` fixtures; see
  `what-this-proves.md`). Reported residuals stay informational, exit
  0, by the standing conflict convention (real exits 1). Still open
  inside this shape: `--backtrack=0` skips the feed loop entirely
  (real still completes its graph -- satisfiable-pin enforcement at
  max=0 needs within-pass enforcement, its own slice);
  reinstall-with-slot-change stays outside the scan gate; the 1854-node
  re-walk itself stays deliberately unported (the `_serialize_tasks`
  validation showed the nodes are not needed for ordering; nothing
  observed needs them for membership beyond what the pins +
  residuals now cover).

  **Correction, 2026-09-16 (#57):** the "needer/othermod triangle" probe
  shape listed above was never actually covered by this residual-
  conflict mechanism in the hermetic case — #54 S1 found the "verified
  live" docstring came from a probe where `keeper` was reachable from
  `@world`, and #54's own fix (gating the reverse-dep scan on
  reachability) made the hermetic triangle's block disappear entirely,
  since it has no installed vdb consumer for this mechanism to see. The
  hermetic triangle's block is produced by a separate, now-shipped
  installed-instance slot-tracking check (backlog #57,
  `docs/history/06.057-directly_requested_hard_atom_conflict.opus.md`), not by
  a dropped reverse-dep pin.
- **`--root-deps` / multi-root, remaining edges.** *Mostly a non-gap for
  this fork* — the ebuilds are all EAPI 7+, where `--root-deps=rdeps` is
  a complete no-op and `BDEPEND`/`IDEPEND` always resolve against the
  running root (which portuale does, `--root-deps` or not). The full
  multi-root graph (a `root` per dependency edge) stays a deliberate
  edge-by-edge approximation; a running-root entry's `PDEPEND` stays a
  target-`ROOT` concern (a permanent non-gap).
- **Slot-operator rebuild v1 cuts — closed 2026-09-12 (#24 S1–S6 + S7
  docs), v2 carved out.** Investigated 2026-09-05: real's slot-operator
  machinery is a *reconciliation* with an undo path
  (`_slot_operator_update_probe`/`_backtrack`/etc.,
  `depgraph.py:2400-3200`); portuale's `slot_operator_rebuild_entries`
  fixpoint had no undo path at all, so "single-pass" and "no
  `--changed-slot` interaction" were the same missing piece, not two —
  see `history/scope-backlog-2026-09-05.md` for the full citations.
  **Shipped:** S1 the complete-mode gate under `--deep` (the a522084
  `B-0` miss was the missing auto-enabled pass); S2 22 oracle pins over
  the `test_slot_operator_*` family (`docs/history/024-oracle.md`); S3 the
  rebuild is a **walked graph node** routed through the `Backtracker`
  (`slot_operator_rebuild_scan` → `BacktrackParams::
  slot_operator_replace_installed` → in-walk seed + flip, real's
  `@__auto_slot_operator_replace_installed__`), so the consumer's deps
  are re-walked, its `:=` re-bound and its merge order real — the
  synthesiser is gone from the default solver (the `--solver=` bridges
  keep it as a documented legacy wrapper); S4 `_eliminate_rebuilds` —
  the nine ordered rules + the graph-aware `:=` binder
  (`bind_slot_operator_deps`, real `_eval_deps` over `_graph_trees`),
  demoting via the `slot_operator_undone` latch (`slotundo-unnecessary`
  MATCHes; a522084 `B-0` is kept by rule 8); S5
  `_slot_change_probe` — the slot-move-without-revbump detector (bug
  456208) schedules the installed child from the merge-bound parent's
  unbuilt `:=`/`:S=` dep (`slotchange-1`/`regslotchange` MATCH), real's
  `--changed-slot` rule 3 landed behaviour-neutrally, and two S2
  expectations were corrected live (the flag half has no `r`/edge in
  real; conflict-mass is the update probe, not this one). S6 L0
  validation: 120 probes, 96 clean, parity 0.800, `portuale/` outputs
  byte-identical to the S0/S1 archives (the slot-op path does not fire
  on the corpus) -- no regression, no new known-divergence. Bug
  614390's `complete` case **shipped 2026-09-16** (#57 S1, K3: the
  installed-instance slot check records the collision and the
  solvable-conflict feedback enforces it —
  `test_oracle_slotop_complete` is a permanent pin, not an xfail).
  **Still cut:** the v2 probe
  family `#24b`–`#24f` (update probe + `check_reverse_dependencies`,
  `slot_operator_mask_built`, `prune_rebuilds`,
  `_slot_conflict_backtrack_abi`, the in-walk unsatisfied probe).
  `IUSE_EFFECTIVE` in the built-dep domain **shipped 2026-08-29**
  (`0ecc581b`: the installed-dep USE-dep check follows real
  `dbapi._iuse_implicit_cnstr` / `_iuse_implicit_built`, bug 640318 —
  recorded `IUSE` ∪ profile `IUSE_EFFECTIVE` ∪ the package's own
  recorded `USE`; unit test
  `recursion_keeps_an_installed_dependency_whose_use_dep_flag_is_only_in_its_built_use`).
  `--changed-slot` itself
  ships standalone (`slot_changed`), and the unbuilt probe keeps the
  pre-existing `--ignore-built-slot-operator-deps` /
  `--rebuild-if-new-slot=n` scan gates (a documented narrowing vs real,
  no v1 oracle).

- **DFS-partial abort path (#19) — Gate-0 decisions recorded 2026-09-11
  (Slice 1 oracle: `docs/history/abort-path-spec.md`, fixtures
  `dev-libs/abort-*-mid/-last`, captures `fixtures/abort-captures/`,
  24 strict-xfail contract tests).** Owner answers: (G0.1) adopt real's
  **exit 1 on abort** for all three oracled shapes (masked-only,
  unserializable cycle, unsat atom) — the `maskneedpkg`/`kwneedpkg`
  CASES exits flip in Slice 5, and the slot-conflict "informational,
  exit 0" convention is reconciled explicitly there; (G0.2)
  **membership + deterministic flat order**, not byte-parity — real's
  tree duplication + `[nomerge]` rows + row-counted `Total:` stay a
  deliberate cut under the dedup-by-design rule (moot for masked/unsat,
  which print no list at all); (G0.3) **all four shapes in v1** —
  including the autounmask+cycle partial-altlist shape (the original
  plasma-meta cluster-A truncation), which still needs a synthetic
  fixture (Slice 3 prerequisite) plus pass-retaining backtrack state;
  (G0.4) the path lands **flag-gated** (`PORTUALE_ABORT_PATH=0`
  fallback), so Slice 2 stays behaviour-neutral.

- **DFS-partial abort path (#19) — Slice 3 (membership/order) shipped
  2026-09-11.** `abort_outcome` / `_abort_outcome` classify the settled
  graph into `ResolveOutcome::Aborted { reason, partial }` on both sides:
  a `NoVisibleCandidate` dependency with a merge-bound requirer →
  `MaskedDep` (has a `MaskedDepReport`) or `UnsatisfiedAtom` (anything
  else, `[use]`-dep mismatches included), empty partial; else a hard
  cycle → `UnserializableCycle { members = cycle_display }`, partial =
  the remainder entries in leaf-drain order. Walk-time beats
  serialize-time (oracle `abort-masked-cycle`). The fourth Gate-0 shape
  was oracled (`abort-au-cycle`, `abort-au-restart-cycle`, spec §4d) and
  is the cycle shape — no `AutounmaskPartial` variant, no
  pass-retaining state. Observable change with the gate on: exit 1 for
  every such abort (the Slice 2 arm, now placed after the circular
  block); 14 CASES + 25 pinned assertions re-pinned 0→1 (`maskneedpkg`,
  `kwneedpkg`, `missingdep`, the `--autounmask-use=n` shapes, `--root-deps`
  build-dep misses, `--usepkgonly` binpkgs with no binary for a dep — all
  "unsatisfiable dep of a to-be-merged parent", real `_add_dep` returns
  0). The list itself is still the full one (Slice 4), the error blocks
  unchanged (Slice 5). Deliberate cuts recorded: first-failure choice in
  BFS admission order when two walk-time failures coexist; installed
  parents' unsatisfied deps never abort (real's
  `_initially_unsatisfied_deps` rescue — the `--deep` sub-cases are
  uncaptured). **Real-tree residue (not the abort path):** plasma-meta/
  podman need the `||` choice to follow real (`>=dev-lang/go` in-graph
  on pass 0, cycle, abort with the remainder when autounmask changes are
  present; `circular_dependency`-map re-resolve otherwise) — portuale's
  `circular_self` pick of `go-bootstrap` on pass 0 hides the cycle. Stays
  under the L0 `truncated` suppression until that `||` slice.

- **Autounmask side findings from the Slice 3 oracle (open, not #19;
  strict xfails `test_autounmask_only_resolve_prints_no_terminated_early_
  notice`, `test_autounmask_cascade_flip_before_dep_walk_pulls_the_gated_
  leaf`, captures `fixtures/abort-captures/dev-libs_{abort-au-plain,
  aucasctop}.*`, spec §4e).** (a) Real prints the "backtracking has
  terminated early" notice only when the autounmask change coincides
  with another failure (`need_config_change` returns on
  `_success_without_autounmask` before setting
  `_autounmask_backtrack_disabled`, `depgraph.py:11713-11717`);
  portuale prints it for every change with backtrack off. (b) Real's
  DFS applies an in-graph `[use]` flip before walking the flipped node's
  own deps when that node was pushed but not yet popped (`aucasctop`:
  `aucascleaf` IS listed, `Total: 4`); portuale's already-resolved-slot
  re-check leaves the `flag?`-gated dep out. The Slice 1 captures were
  also re-verified with a clean `/etc/make.local` (the host file had
  leaked `--binpkg-respect-use=y` → `--autounmask-use=n`): unchanged.
   Also noticed (pre-existing, not introduced here): `--json` on
   `abort-masked-mid`/`abort-unsat-mid` orders the `no_visible_candidate`
   entry differently in Rust (BFS admission position) and Python (after
   the sibling leaves) — invisible in the text modes, which are
   byte-identical; the contract suite never diffs `--json` on those.
   (Slice 5 correction: that order gap never existed — it was a stale
   binary + a `"None"`-vs-`""` installed-node label artifact, both
   resolved; `--json` merge_order is byte-identical on those atoms, and
   the label renders `""` on both sides like Rust's `unwrap_or("")`.)

- **DFS-partial abort path (#19) — Slices 4+5 (rendering + error-block
  wiring) shipped 2026-09-11, closing the item.** Slice 4 renders the
  outcome's partial instead of `entries` on every mode (`-p`/`-pv`/
  `-pvt`/`--columns`/`--debug`/`--json`): masked/unsat show no list and
  no `Total:`, cycles show the flat remainder with counters over its
  rows; the duplicate re-display is skipped on a gated cycle abort;
  `--json` gains the `aborted` reason field with `entries` as the
  partial list, exit 1 in every format. Slice 5 wires the consumers:
  the circular block prints before the autounmask section on a gated
  cycle abort (real `display_problems` order) and is suppressed on a
  masked/unsat abort; disclosures re-emit in full-entries order (stderr
  sequence unchanged — their move into the `AbortReason` block is
  deferred, content identical). The 24 Slice-1 xfails are plain passing
  tests; remaining strict xfails: the two spec-§4e autounmask findings
  (not #19) and one `--debug` narration (Python trace shows the
  pre-flip USE on a backward-cascade Child: line, real+Rust post-flip).
  Deliberate cuts carried forward: tree nesting + `[nomerge]` +
  row-counted `Total:` (dedup-by-design, Gate G0.2); first-failure
  choice in BFS admission order; installed parents' unsatisfied deps
  never abort (real's `_initially_unsatisfied_deps` rescue).
  **Gate G0.1 reconciliation (Slice 5.6):** exit 1 covers the three
  unfixable abandon shapes (masked/unsat/cycle — the resolver cannot
  proceed, no list exists). Slot conflicts keep the standing
  informational exit 0: the backtrack loop reconciles the solvable ones
  (resolution *succeeds* with notices) and unsolvable residuals print
  with actionable suggestions — a completed resolve with diagnostics,
  not an abandonment; 6 CASES entries pin exit 0, and flipping them is
  out of #19's scope (real exits 1 there via a different
  `select_files` failure — a documented divergence, as before).

## §A triage (2026-09-27)

One row per §A item still listed as open (P-R4 step 2, owner B5:
diagnosis only, no product code). Real-source line numbers are from the
vendored 3.0.82.2 tree (`pmtest/3rdparty/portage/lib/`); portuale paths
are this repo's `rust/`. No container probe was run (rule 13); every
probe below is an existing fixture/pin or a described shape.

| row | real-source pointer | smallest probe | verdict | cost |
| --- | --- | --- | --- | --- |
| `--backtrack=0` feed-loop skip | `_emerge/depgraph.py:_resolve_conflicts` (:9444: calls `_complete_graph()` with no `_allow_backtracking` gate) + `_complete_graph` (:8562) | #107's reference workload: installed `dev-libs/weston-16.0.0`'s recorded `<media-libs/libdisplay-info-0.4.0:=` pin. Real withholds 0.4.0 in-pass (the consumer is a nomerge node, its atom is a parent atom at selection); portuale settles pass 1 (`lib.rs:25872`: `backtrack_max == 0` discards `collect_feedback`'s `Feedback`) so the pin needs within-pass enforcement | **fixed** (#209 DONE 2026-09-28; filed as fixable, in scope) | medium |
| reinstall-with-slot-change | `_emerge/depgraph.py:_complete_graph` (:8619-8648: a slot/sub-slot change without revbump counts as `version_change`, auto-enables complete mode, and re-seeds the required sets so the consumer's atom constrains selection) | described shape, no fixture yet: package reinstalled at a new slot (same version) while an installed consumer holds a built `:=`/`<` pin against the old slot. Portuale's `reverse_dependency_constraints` (`portage-repo/src/lib.rs:14729`) only fills its `upgrading` map from `Upgrade`/`Downgrade` outcomes, so a `Reinstall` never constrains | **fixed** (#210 DONE 2026-09-28; filed as fixable, in scope) | small |
| 1854-node re-walk | `_emerge/depgraph.py:_complete_graph` (:8677-8731: required-set re-seed, `@world`/`@selected`/`@system` as nomerge nodes) | the `_serialize_tasks` validation (`what-this-proves.md`: 1854 real nodes vs portuale's 462-node closure, identical merge list) + #107's 2026-09-27 re-probe (same merge set both sides; the only delta is the skip-warning block, owned by #25's parent-atom model); the hermetic r25 form of that delta is closed by #236 (2026-09-29: `_minimize_children` + the update probe's forcing half, real's one silent pass), and the live #107 workload by that batch's Slice D (#107 DONE 2026-09-29: installed use-deps matched by vdb USE in the collapse) | **deliberate cut** (ordering needs no nodes; membership is covered by the reverse-dep pins + residuals) | — |
| #24b update probe + `check_reverse_dependencies` | `_emerge/depgraph.py:_slot_operator_update_probe` (:2576) + `_slot_operator_check_reverse_dependencies` (:2472; gates at :2622, :2738, :3131, :8786) | described shape, no fixture yet: an installed parent's `:=` dep where an available higher-version child should schedule a rebuild/reinstall (the `conflict-mass` shape #24 S5 names is this probe). Portuale's `slot_operator_rebuild_scan` doc comment still lists it as a cut (`lib.rs:15066`) | **fixed** (#211 DONE 2026-09-28; filed as fixable, in scope) | medium |
| #24c `slot_operator_mask_built` (+ every binary half) | `_emerge/depgraph.py` mask sites (:2383, :2427-2431, :2901-2903) enforced via the backtrack-config restart (:5703-5712) | described shape, no fixture yet: a built (binary/installed) package whose slot-op dep real masks (`slot_operator_mask_built`) so the solver avoids it. Same `lib.rs:15068` cut note | **fixed** (#212 DONE 2026-09-28; filed as fixable, in scope) | small |
| #24d `prune_rebuilds` | `_emerge/depgraph.py` (:5763-5780: `_slot_operator_replace_installed` + `_get_missed_updates()` set `config["prune_rebuilds"]` and restart; `_ENABLE_PRUNE_REBUILDS` :628, `prune_rebuilds` param :710) | described shape, no fixture yet: a slot-op replace set with missed updates, where real restarts in prune mode and drops the unnecessary rebuilds | **fixed** (#213 DONE 2026-09-28; filed as fixable, in scope) | medium |
| #24e `_slot_conflict_backtrack_abi` | `_emerge/depgraph.py:_slot_conflict_backtrack_abi` (:2282: a built parent's soname/`:=` conflict atom schedules the parent rebuild via the update probe) | described shape, no fixture yet: a slot conflict whose parent is built and rebuildable, where real rebuilds the parent instead of reporting. Builds on #211's probe | **fixed** (#214 DONE 2026-09-28; filed as fixable, in scope) | medium |
| #24f in-walk unsatisfied probe | `_emerge/depgraph.py:_slot_operator_unsatisfied_probe` (:2817) + `_slot_operator_unsatisfied_backtrack` (:2881), fired at :3447-3458 for a built-`:=` dep of a masked parent | described shape, no fixture yet: an installed parent with an unsatisfied built `:=` dep where a replacement parent exists in the tree | **fixed** (#215 DONE 2026-09-28; filed as fixable, in scope) | medium |
| built-dep `IUSE_EFFECTIVE` | `portage/dbapi/__init__.py:_iuse_implicit_cnstr` (:240) / `_iuse_implicit_built` (:237, bug 640318) | unit test `recursion_keeps_an_installed_dependency_whose_use_dep_flag_is_only_in_its_built_use` (`lib.rs:35802`: installed `USE="divergedflag"` satisfies `[divergedflag]` although the current ebuild dropped the flag) | **already shipped** (`0ecc581b`, 2026-08-29) | — |
| `need_rebuild` fixture | `slot_collision.py` `need_rebuild` scan; portuale `pretend.rs:8446` + `slot_pullers` recording (`lib.rs:17653`) | no fixture can trigger it: #27 S2 removed the built-`:=` append, so no installed-parent puller conflict can form; the renderer stays dormant fed by live-token pullers | **deliberate cut** (owned by #27) | — |
| instance display order | — (resolved-first vs real's arbitrary set-iteration order) | none: no semantic content, pre-existing | **deliberate cut** | — |
| tree nesting / `[nomerge]` / row-counted `Total:` + backtrack-masking cycle members out | Gate G0.2 (dedup-by-design) | covered by the #19 slices' pins (flat remainder list, unique-package counters) | **deliberate cut** | — |
| blocker/uninstall interleaving | — | had been filed as #72; #72 B0b-B5 shipped the `[uninstall]` rows | **already shipped** (#72, 2026-09-17) | — |
| bug 614390 `complete` case | real `_add_pkg` slot-parent check | `test_oracle_slotop_complete` (permanent pin since #57 S1 K3) | **already shipped** (#57, 2026-09-16) | — |
| `\|\|` choice on plasma-meta/podman (go-bootstrap `circular_self` pick hides the cycle) | `_emerge/depgraph.py:_create_graph` (:3254: `_dep_stack` push/pop order decides which `\|\|` branch is live when the cycle forms) | real-tree shape only, no hermetic fixture yet: host `@world` plasma-meta/podman where real takes in-graph `>=dev-lang/go`, cycles, and aborts with the remainder under autounmask (else `circular_dependency`-map re-resolve); portuale picks `go-bootstrap` via the `circular_self` bolt-on (`lib.rs:11575`) and never sees the cycle. Under the L0 `truncated` suppression | **fixed** (#216 DONE 2026-09-28; filed as fixable, in scope) | medium |
| autounmask (a): "terminated early" notice on a lone change | `_emerge/depgraph.py:need_config_change` (:11713-11717 returns on `_success_without_autounmask` before `_autounmask_backtrack_disabled` is set at :11752) vs portuale `pretend.rs:12891` (prints for every change with backtrack off) | fixture `dev-libs/abort-au-plain` + strict xfail `test_autounmask_only_resolve_prints_no_terminated_early_notice` (captures `fixtures/abort-captures/dev-libs_abort-au-plain.*`) | **fixed** (#217 DONE 2026-09-27; filed as fixable, in scope) | small |
| autounmask (b): in-graph `[use]` flip before the flipped node's dep walk | `_emerge/depgraph.py:_create_graph` (:3254-3271: `_add_dep` only pushes onto `_dep_stack`; `aucasclate` pops first and flips still-unwalked `aucascmid`) | fixture `dev-libs/aucasctop` + strict xfail `test_autounmask_cascade_flip_before_dep_walk_pulls_the_gated_leaf` (captures `fixtures/abort-captures/dev-libs_aucasctop.*`) | **fixed** (#218 DONE 2026-09-28; filed as fixable, in scope) | medium |
| first-failure choice in BFS admission order | `_emerge/depgraph.py:_create_graph` (:3254-3271, returns at the first failing `_add_dep`) + `_autounmask_breakage` (:12262-12280) | the `aub0` two-losing-deps family: `test_autounmask_use_breakage_argument_order_text_matches_real` (16 cells), fixture-oracle `l0-fixture-oracle-244.txt` | **fixed where it shows** (#244 DONE 2026-09-29: the breakage clean pass is cut to real's fail-fast walk by a post-pass replay; other abort paths still classify in BFS order, with no fixture carrying two failures there) | — |
| installed parents' unsatisfied deps never abort | `_emerge/depgraph.py:_complete_graph` (:8760-8767: `_initially_unsatisfied_deps` rescue) | none: recorded as a deliberate cut in the #19 S5 close-out | **deliberate cut** | — |
| unbuilt-probe `--ignore-built-slot-operator-deps` / `--rebuild-if-new-slot=n` scan gates | #24 G0.6 (`--rebuild-if-*` stays out of the rebuild path) | none: a documented narrowing vs real, no v1 oracle | **deliberate cut** | — |
| "Backtracking exhausted" timing line | `Dependency resolution took X s (backtrack: N/M)` | none: timing is non-deterministic, portuale is a deterministic tool | **deliberate cut** | — |
| `soname` reason key | — (`portage-dep` cannot parse soname atoms; flattening drops them before the renderer) | unreachable by construction | **deliberate non-gap** | — |

Stale claims fixed by this triage: bug 614390 `complete` case (shipped
#57), built-dep `IUSE_EFFECTIVE` (shipped `0ecc581b`), blocker/uninstall
interleaving (shipped #72), the `need_rebuild` "blocked on the vdb walk"
parenthetical (the walk shipped as 025 A4; dormant by #27 S2 instead),
and the "installed-parent atoms are never recorded in `slot_pullers`"
clause (recorded from live-token pullers since 025 A4 / #27 S2).

### B / C / D / E — complete; residual documented cuts only

**B. Scheduler / build orchestration** (2026-09-04): merge-hook log
capture, tokio-runtime kill-in-flight, `mtimedb["resume"]` rotation,
`--ask` TTY/re-prompt, `elog` syslog/custom, `elog` `mail`/`mail_summary`
(Tier 1: MIME + sendmail-binary/plain-SMTP delivery, per-package and
run-wide summary; STARTTLS stays a documented cut),
`FEATURES=compress-build-logs` (Tier 1: `.gz` log paths + gzip pump +
gunzip tails), resumed binary entries resolving from local `$PKGDIR`
only (Tier 1: the binhost fallback is gated on `remote_binary`).
Complete; no residual cuts.

**C. Config resolution depth** (2026-09-03; later refined by the
per-level `USE_EXPAND` fold, slices J-neovim / P). The whole `USE_ORDER`
chain incl. per-profile-level `defaults` interleaving, `env.d` from
`eroot` (Tier 1, not `config_root`), and the per-entry expand map for
`package.env` files (Tier 1: global-map + within-file/cross-file
chaining; `env.d` values verified already-correct literal/order). No
residual cuts (the broot half of `_get_env_d`'s two-file merge stays a
documented cut: no distinct `BROOT`, and host `/etc/profile.env` must
never leak into deterministic resolution).

**D. Sandbox / build isolation** (2026-09-04): the `FEATURES` isolation
set (`unshare` + `sandbox`) wraps the six `src_*` phases;
`network-sandbox` / `live` / `test_network` exemptions; real `FEATURES`
passthrough to the phase env; `Packages`-index `USE` back-fill;
per-package `package.env` on standalone `ebuild <file> <phase>` runs
(Tier 1: atom-matched on the ebuild's md5-cache identity) and
`PORTAGE_RESTRICT` / `PROPERTIES` reduction on the config-`USE`
`depend` phase (Tier 1). **#95 closed 2026-09-20** (branch
`backlog/95-package-env`, plan
[`history/01.95-package_env_acceptance.opus.md`](history/01.95-package_env_acceptance.opus.md)):
the per-package env-var set now uses real `_grab_pkg_env`'s acceptance
set — everything except `_non_user_variables` (`PROFILE_ONLY_VARIABLES`
∪ `env_blacklist` ∪ `CONFIG_PROTECT`) and protected `PKGUSE`, minus the
keys portuale's own phase pipeline owns (`ENVIRON_FILTER`,
`PORTUALE_COMPUTED`), with empty values kept (real blanks) and
incrementals appended within the container then folded onto the
run-wide base (`regenerate()`'s `-*`/`-tok` sorted union). Residues
filed: #98 (per-package `FEATURES`), #99 (per-package
`PORTAGE_TMPDIR`), #100 (standalone run-wide config env), #101 (real's
calling-env-over-`pkg` precedence). SELinux sandbox,
`userpriv`/`fakeroot` — non-goals (Part 3).

**E. Binary packages / fetch** (substantially complete 2026-09-04..09):
remote-binhost MD5+SHA1 indexing, gpkg mtime revalidation,
binpkg-multi-instance for both formats, `--binpkg-changed-deps` /
`--rebuilt-binaries` / `--use-ebuild-visibility` overrides, `.sig`
signing/verification, `BUILD_TIME`-vs-installed reinstall, quickpkg
multi-instance. `identical_binary` and `--useoldpkg-atoms` +
multi-instance were investigated and found already-correct. Fetch
candidate ordering / `RESTRICT=primaryuri` **shipped (Tier 1)**:
local flat-layout mirrors, public `GENTOO_MIRRORS`, inline
`mirror://` expansions, literals (appended, or prepended with the
third-party group under `primaryuri`), plus `FEATURES=force-mirror`.
2026-09-14 (backlog #14, `history/backlog_tier_1_sliced.opus.md` §4): per-mirror
`layout.conf` + `.mirror-cache.json` (the real Gentoo mirrors are
`filename-hash` only -- flat 404s), `tried_locations`, the checksum-failure
primary-uri switch + `PORTAGE_FETCH_CHECKSUM_TRY_MIRRORS` cap, `fsmirrors`
copies, and one candidate list per distfile. The corrupt-download rename
**shipped** with the owner-decided deterministic suffix (D3,
`_checksum_failure_<N>` + real's `Refetching...` line); the third-party
shuffle stays a deliberate cut (D4). Design + shipped-state
consolidation: [`history/01.014-fetch_candidates_mirrors.md`](history/01.014-fetch_candidates_mirrors.md).
Remaining transport residue (not part of #14's F-slices, filed as
backlog #70): `FETCHCOMMAND`/`RESUMECOMMAND` overrides and
`PORTAGE_RO_DISTDIRS` are not honoured by portuale's own downloads
(`FEATURES=distlocks` stays a documented cut).


### F. Whole `emerge` actions

The action and modifier-flag surface is broadly complete — `--regen`
stale-entry pruning + eclass masters-chain lookup, `--check-news` real
`.unread`/`.skip` write-back, `--info <atom>`'s `( )` force/mask wrap +
ANSI USE colour all shipped 2026-09-05, see `what-this-proves.md`'s
"Whole emerge actions backlog" entry for the cited detail. Remaining:

- `--info` **config-layer completeness shipped 2026-09-07**: portuale now
  reads `cnf/make.globals` (the base db, via a new multi-line-quote /
  apostrophe-comment-safe `logical_lines`), `/etc/profile.env` (the
  `env.d` db — `CONFIG_PROTECT*` fragments + scalars like `LANG`/`LEX`),
  and `<PORTDIR>/profiles/info_vars` (the extra `myvars` names). The
  `const.INCREMENTALS` displays (`FEATURES`, `CONFIG_PROTECT`,
  `CONFIG_PROTECT_MASK`, `ENV_UNSET`) are `-*`/`-tok`-resolved then
  sorted, exactly as real `config.regenerate()` stores them
  (`Config::resolved_incremental`); `USE_EXPAND` variable display values
  are USE-consistent-resolved (`-* intel …` → `intel …`,
  `GRUB_PLATFORMS`); `CBUILD` defaults to `CHOST`, `PORTAGE_CONFIGROOT`
  is stamped; env-only `info_vars` (`SHELL`) fall through to the process
  env. `Binary Repositories:` now shows `location` + `verify-signature`
  in real `BinRepoConfig.info_string()` field order. Verified
  byte-exact against a live `emerge --info` for **every** `VAR="…"` line
  + both repo blocks. Dual-language, contract-pinned
  (`test_info_stacks_make_globals_profile_env_and_info_vars`).
  **Follow-on shipped same day**: (b) and (c) below are now closed —
  `UseManager.extract_global_USE_changes` (the `*/*` user-`package.use`
  fold onto global USE, USE_EXPAND shorthand included) + global
  `use.force`/`use.mask` applied to the `--info` USE line and USE_EXPAND
  values (`resolved_global_use`, real `regenerate()`'s trailing
  `myflags.update(useforce); difference_update(usemask)`); and
  `RepoConfig` gained `sync_type`/`sync_uri`/`volatile`/
  `module_specific_options` with the global `/usr/share/portage/config/
  repos.conf` merged under the user's, so the `Repositories:` block
  prints real `info_string()`'s fields. The `USE=` line and both repo
  blocks now `diff`-clean against a live run.
  **Host-state header shipped 2026-09-07** (the last `--info` piece):
  the `Portage <ver> (python…, <profile>, <gcc>, <libc>, <kernel>)` line
  (portage/glibc from vdb, gcc from `gcc -dumpversion`, profile a
  faithful `get_profile_version` port, kernel from `uname`), the
  65-char rule (+ centred `System Settings` title under `--info <atom>`),
  `System uname:` (real `platform.platform(aliased=1)` rebuilt from
  `uname` + `/proc/cpuinfo` + glibc), `KiB Mem:`/`KiB Swap:`
  (`/proc/meminfo`), per-repo `Timestamp of repository`
  (`metadata/timestamp.chk`) + `Head commit of repository` (`git
  rev-parse HEAD` for a git repo), the `sh:`/`coreutils:`/`ld:` probes,
  and the `info_pkgs` version table (six hardcoded atoms +
  `profiles/info_pkgs`, one-level `expand_new_virt` for
  `virtual/os-headers`, `<ver>::<repo>` rows). `diff <(emerge --info)
  <(portuale emerge --info)` is now a **single line** — the `KiB Mem`
  free value, which changes between the two process spawns. The
  contract's `--info` `rust==python` checks run through a
  `_normalize_info` regex filter that blanks the host-state values to
  `XXX` first. The 1-byte trailing-newline mismatch is fixed. `--info`
  is now byte-for-byte parity with real modulo genuinely-live memory.
- `--info`: the
  `(non-installed binary)` candidate path and the `pkg_info()` phase run
  itself both shipped 2026-09-05: `--usepkg --info` now selects the
  highest local `$PKGDIR` binary that defines `pkg_info()` and renders
  its `(non-installed binary) was built with the following:` block, and
  for every selected ebuild/binary/installed package that defines
  `pkg_info()` portuale prints `>>> Attempting to run pkg_info() for
  '<cpv>'` and actually runs the phase. The deterministic message is
  dual-language contract-tested; the phase's own output is Rust-only
  (`test_portuale.py`), the same test-architecture split
  `--config`/`--regen` use. The empty-`DEFINED_PHASES` falsy-check quirk
  (real `actions.py:2350`: an installed match with no `DEFINED_PHASES`
  file at all still gets `pkg_info()` attempted, while `"-"` does not) is
  matched now too (2026-09-06). The installed block's `CHOST`/
  `CFLAGS`/… **shipped 2026-09-08**: read from the vdb
  `environment.bz2` via real `_aux_env_search` (a pure-Rust `bzip2`
  backend in `portage-repo` -- default `bzip2` 0.6 over
  trifectatechfoundation's libbz2-rs-sys, zero C linkage, so the
  musl-static story and the subprocess-free boundary both hold; the
  C `bzip2-sys` backend stays off), including the `var_assign_re` /
  multi-line-continuation parser, the missing-file-means-all-`Unset:`
  rule, and the present-but-empty-matches-empty-prints-nowhere rule
  (see `what-this-proves.md`);
- `--regen` — **complete (2026-09-09)**: `--jobs`/`--load-average`
  threading (`thread::scope` dispatch with real `AsyncScheduler` /
  `PollScheduler._can_add_job` semantics + the per-builddir key
  serialization matching real `doebuild()`'s `EbuildBuildDir` lock;
  byte-identical cache *and* stdout vs serial; `--jobs=0` = CPU count
  per real `main.py:1023-1041`); the `_pull_valid_cache` shortcut (skip
  the `depend` phase when the on-disk entry is already valid --
  performance only, content-identical; the file is left untouched,
  mtime preserved); and `metadata_regen_retry`'s `cp_retry` (re-run a
  whole cp whose phase failed with an *unexpected* returncode --
  exit-code semantics: the phase's own exit verbatim, setup failures
  code 1, up to 3 passes, first-seen cp order for determinism; a
  finally-failed cpv is dropped from the valid set so no stale entry
  survives). One deliberate divergence, documented in `regen.rs`:
  real `emerge --regen`'s own `action_regen` never retries -- the loop
  is `egencache`'s path, folded into portuale's single regen tool.
  See `what-this-proves.md` for the cited detail.
 - `--check-news`: versioned/slotted `Display-If-Installed` atoms
   (2026-09-05), a `[use]`-dep in the atom (2026-09-07, checked against
   the matched version's vdb `IUSE`/`USE` via `use_deps_satisfied` —
   `portage_repo::installed_pkg_iuse_and_use`), a malformed atom
   making the whole item invalid (2026-09-07, moved into
   `news_item_valid`), and the `News-Item-Format` 1.x/2.x EAPI
   atom-validity gate (2026-09-08, real `isValid`'s `eapi="0"`/`"5"`
   split) are all handled now — the gate is implemented as a narrow
   field check (1.x rejects `:slot`/`:sub`/`:=`/`:*`/`[use]`, 2.x keeps
   parse-at-all), *not* a `portage_dep` EAPI parametrization, so no
   Part 3 non-goal is crossed (the backlog's earlier "needs EAPI
   parametrization" premise turned out stale);
- `--metadata` is a functional no-op (portuale reads
  `metadata/md5-cache` directly; since #41 C3 the only depcache entries
  it writes are the ebuild-fallback ones it generated itself, so there
  is no `metadata-transfer` pass to run);
- `--sync` is a permanent non-goal (points at `emaint sync`); GLSA /
  `@security` is not in scope.

### G. Shell backend

- **Track B shipped (2026-09-14; re-pinned 2026-09-20 and again
  2026-11-15).** Five `brush` bugs found running real portage phases —
  here-tag tokenizer corruption, `declare -f` here-document
  serialization (incl. quoted tags), the pipeline-function deadlock,
  fatal-on-parse-error `source`, and IFS-dependent brace expansion —
  are fixed on per-bug `fix/*` branches, written up with
  `git format-patch` exports in `docs/brush-pr/`. The 2026-11-15 re-pin
  moved the thin fork to upstream `6a688f19`: the tokenizer fix
  ([#1416](https://github.com/reubeno/brush/pull/1416)) and the
  pipeline-stage fix
  ([#1276](https://github.com/reubeno/brush/pull/1276)) landed upstream
  and are no longer carried; fixes 02 and 04 stay (`59e9b380`), and fix
  05's implementation was superseded by upstream's own IFS rework
  ([#988](https://github.com/reubeno/brush/pull/988)), so only its
  `IFS=` regression test remains. The compiled-ebuild smoke that
  motivated Track B is green (see `docs/brush-pin.md` "Current pin" and
  `what-this-proves.md`'s Track-B section). **Open:** open the three
  still-relevant upstream PRs (user's GitHub auth, B6), then drop the
  fork and revisit the `--shell` default.
- the phase-execution default stays `bash`, not the embedded `brush`:
  flipping it back is a separate owner decision after the PRs land.
- **Sixth brush incompatibility found 2026-09-20, fixed 2026-09-23
  (backlog #94 DONE, Phase 6 S1–S4); the `export` half landed upstream
  2026-11-15.** Declaration builtins
  (`export`/`declare`/`local`) never assignment-expanded a non-literal
  name, so `export ${var}=value` was a silent no-op (upstream
  `reubeno/brush` main `6bada559` — the previous pin's base — still
  affected; `export`'s half is upstream [#1564](https://github.com/reubeno/brush/pull/1564)
  since the 2026-11-15 re-pin). Real
  `toolchain-funcs.eclass::_tc-getPROG` sets the compiler vars this way,
  so `--shell brush` failed `tc-check-openmp` consumers in `pkg_pretend`
  (live: `media-gfx/gimp`). Upstream's open, breaking
  [#1280](https://github.com/reubeno/brush/pull/1280)
  ("centralize assignment expansion + overhaul declaration builtins")
  remains the long-term fix path for the `declare`/`local`/`readonly`/
  `typeset` half, which the fork still carries (re-pinned 2026-09-23
  `4edb1f43` → `eb3b6c7b`, now `59e9b380`, guarded by the
  `exportexpandpkg` fixture). One of the two blockers to the default
  flip is gone (the other is #5's now-three unopened PRs); details in
  `brush-pin.md` and
  `docs/brush-pr/06-declaration-assignment-expansion.md`.
- periodic re-pin to keep up with upstream `reubeno/brush` `main` (see
  `brush-pin.md`'s checklist).

### H. The `mrg` applet + `mrg-director`

`mrg` is a clap front end over portuale's own emerge codepath
(`to_emerge_argv` → `pretend::run`) — resolution output and exit codes
are literally `emerge`'s. The parser covers the full `lib/_emerge/main.py`
surface. **Open: nothing** — everything
open for the emerge codepath (the other Part 2 sections) is open for
`mrg` by definition.

**`mrg-director`** (eight-slot contract layer, "Section H complete"):
`Resolver`, `PackagesDb`, `RepoCache`, `Fetcher`, `MergeEngine`,
`BinpkgIndex`, `NewsSet`, `SchedulerPolicy` — traits + ≥1 impl each.
**Production traffic (Tier 2.28, 2026-09-10; re-verified 2026-09-13;
H1/H2/H3 2026-09-14):** `SchedulerPolicy` (via
`run_build_scheduler`), `MergeEngine` (the binary crate's
`SourceEngine`/`BinaryEngine` adapters execute every `run_merge_plan`
unit and the serial source-merge loop through the seam), `NewsSet`
(binary-crate `FilesystemNews` evaluates every `--check-news` repo
through the seam), `Fetcher` (H1: the `fetch_src_uri` candidate loop
dispatches every per-candidate download through `WgetFetcher` via
`FetchRequest`; Manifest verification and the `fsmirror` pre-copy stay
at the call site), `PackagesDb` (H2: `owns_path` reads merge-time
CONTENTS through `VdbReader`; `find_owners` left the seam in #305 S8 and
asks the installed-database backend's `owners` index; `reverse_dependents` still has
no production caller -- depclean's parent data is a different shape
computed inside `portage-repo`), `BinpkgIndex` (H3: the remote
`Packages` lookup in `merge_one_binary_entry` goes through
`RemoteBinhostIndex::metadata_with_source`, which carries the owning
binrepo name so the download recovers its `sync-uri`/
`verify-signature`; `PkgdirBinIndex` is still test-only because the
local merge path resolves files by `$PKGDIR` scan, not by index).
`RepoCache` stays a conformance marker (`H4`, after C3). `Director` is
test-only. Tracking: `backlog-tasks.md` #28 (`NewsSet` is a permanent
single by design).

**Hard invariant: `mrg` is portuale-only — no portage counterpart.**

### I. Container test bed — L2–L5

L0 (resolver parity) + L1 (merge parity) are shipped and run live
(`pmtest/differential-test-bed/README.md`). **L2 shipped 2026-09-13**: `layers/l2/*`,
`TEST/run/l2-portuale-builder.sh`, `compare/gpkg-structure.sh` +
`gpkg-diff.sh`, `diff.py --layer l2/--tolerate-payload`. The `porttest`
fixture track is green with every `l2-*` allowlist entry deleted
(`l2-20260913T232955Z`), and the real `l1-merge.txt` set is green both
directions (`l2-20260914T032915Z`: cross-install 0 unexplained, control
0/0; #37/#38/#39/#40/#43 all closed). L3–L5 planned in
`history/real-world-testing.md` §5/§14 and distilled for execution
into `real-world-testing.md` (§2–§8: controls, triage, L2–L5 designs,
risks, metrics). L4 and L5 have since shipped (2026-09-26, #31/#32
DONE); `l3-core` has run twice more (P17, then P-C3 2026-09-27, #30
DONE):

- **DONE 2026-09-14 — L2** — portuale as builder: `emerge -b` the L1
  set from source, structural `.gpkg.tar` checks (`gpkg-structure.sh`),
  cross-install (portuale-built archive merges under portage and vice
  versa). Both PMs build the whole real closure, every archive pair is
  `gpkg-diff strict hard=0`, and both cross-install directions are 0
  unexplained (`TEST/findings/l2.md`; plan
  `docs/history/029_portuale-as-builder.deepseek.md`).
- **IN PROGRESS 2026-09-14 — L3** — full source-build parity: both PMs
  build `@system` / a desktop `@world` from source with
  `SOURCE_DATE_EPOCH` + `-j1`; diff VDB metadata + CONTENTS structure
  (tolerate compiled-artefact sha diffs). Harness shipped and the
  portage-vs-portage control pair is 0 unexplained on `l3-smoke`; the
  candidate surfaced four producer classes (two fixed with tests, two
  filed) and `l3-core`/`@system` are not started per the S4 stop rule.
  `l3-core` has since run twice (P17 `l3-20260925T074707Z`, then P-C3
  `l3-20260927T080452Z`: candidate 347/345/2, control 0 unexplained)
  and #30 is DONE 2026-09-27. Two more runs at `-j28`:
  `l3-20260928T195717Z` (4 news-file rows, fixed as #258) and
  `l3-20260929T082541Z` (candidate 19/19/0, control 1/1/0; #191 DONE).
  `@system` still not started.
  `TEST/findings/l3.md`; plan `docs/history/030_L3-source-build-parity.deepseek.md`.
- **DONE 2026-09-26 — L4** — `mrg` remote merge over SSH (`remote-merge.md` §6). Bed shipped: `differential-test-bed/run/l31-remote-merge.sh` (loopback sshd + container ROOT); candidate `l31-20260926T061556Z`, control green; classes filed as #169–#172.
- **DONE 2026-09-26 — L5** — lifecycle & failure injection: `-C` / `--depclean` diffs, soname bump → preserved-libs, `CONFIG_PROTECT`, `--resume` after SIGKILL, disk-full / corrupt-archive / binhost-500 fault injection. Bed shipped: `differential-test-bed/run/l32-lifecycle.sh` (life-cycle C1–C4 + fault F1–F3); classes filed as #167/#168 and #173–#175.

### J. Alternate `--solver=` backend (pubgrub)

Selected at runtime; drives lu-zero's `portage-atom-pubgrub`
bridge over the same facts
(`portage-repo/src/solver_bridge.rs`). Plumbing is well-tested against
tiny synthetic fixtures (`test_portuale.py`); it broke at
real-tree scale (smoke-tested 2026-09-10, not fixed then):

- **`--solver=resolvo` is effectively non-functional on real targets** (CLOSED in #755 with the backend; #33) —
  the bridge's `install_order` cannot linearise any closure containing a
  toolchain cycle (glibc↔gcc↔perl — nearly every real target), and
  `solver_bridge.rs` surfaces the raw `Debug` of the leftover ids
  (`dependency cycle left unorderable: [280, 53, …]`). Works only on
  trivial cycle-free closures.
- **`--solver=pubgrub` massively over-merges** once the closure is
  non-trivial (`net-libs/nodejs`: 48 packages vs portage's 8). It appears
  to feed pubgrub the over-approximated reachability closure (both
  branches of every `flag?()` followed) as the actual dependency graph.
  **FIXED 2026-10-15 (#34 S0–S6):** the bridge now plans the same
  packages and N/S/U/D/R letters as Portage in the five pretend modes
  (`-pv -pvu -pvuD -pvuDN -pve`); unexplained findings 0 after the
  `l0-pubgrub` allowlist (residues #363–#368; numbers in
  `LLM/evidence/2026-10-15-34-z.md`).
- Bridge output carries the forced-flag `( )` USE markers (Tier 1 --
  same `forced_or_masked_flags` call as the walk).
- `GraphResult`'s circular deps are wired from the bridge result (Tier
  1 -- `find_hard_cycles` over the entry `deps` edges); `slot_conflicts`
  and `autounmask_*` stay empty by construction (a solved engine plan
  admits no same-slot divergence, and no relaxation loop ran) -- so no
  `[slot conflict]` / "USE changes are necessary" block under
  `--solver=`, and an invisible candidate still fails instead of
  suggesting a flip. The module doc's "v1 cuts" list is current again
  (Tier 1 doc refresh: blockers, ABI rebuilds, merge-order edges,
  markers, circular deps all named as wired).

These predate the current merge — the `--solver=` bridge has been this
way since it was added. `docs/history/solver-backends-analysis.md` has the
backend comparison.

### K. L2 producer parity — portuale as *builder* (filed 2026-09-13)

The L2 container bed (`TEST/run/l2-portuale-builder.sh`) exposed what
portuale cannot yet produce. Evidence, repro commands and adjudications:
[`differential-test-bed/findings/l2.md`](../../pmtest/differential-test-bed/findings/l2.md). The `porttest` fixture
track runs green modulo these (temporary `owner: portuale-bug`
allowlist entries in `known-divergences.yaml`, `layer: l2`); the
`l2-bpkgonly-env` (#37) and `l2-gpkg-dostrip-splitdebug`/`-docompress`
(#38) entries are closed (2026-09-13), and the real L1 set's remaining
blockers are the #39 entries plus the test-bed GPG check below.

- **FIXED 2026-09-13 (#37 S1-S4) — build phase env is a curated
  whitelist, not the resolved config env** (`l2-bpkgonly-env`, HIGH).
  Missing: the profile's implicit USE (`amd64`, `elibc_glibc`,
  `kernel_linux`), resolved `FEATURES`, multilib vars
  (`MULTILIB_ABIS`/`DEFAULT_ABI`/`LIBDIR_*` — `get_libdir` returned
  `lib`, so oniguruma installed to `/usr/lib` and jq's configure could
  not find it), `SLOT`, `PORTAGE_REPO_NAME`/`REPO_REVISIONS`, and for
  `--buildpkgonly` the graph entry's `build_env` at all. The source
  build path now threads `portage_profile::phase_environ` (real
  `config.environ()`) into the phase env on `emerge`, `--resume` and
  `--buildpkgonly`; the allowlist row is deleted, porttest is green
  from a clean run, archives' `environment.bz2` normalise equal, and
  oniguruma lands in `/usr/lib64` (evidence: `TEST/findings/l2.md`
  S4/S5; plan: `docs/history/037_Build-phase-env-completeness.plan.md`).
- **FIXED 2026-09-13 (#38 S0-S5) — no packaging transforms**
  (`l2-gpkg-dostrip-splitdebug`, HIGH). The gates were already the real
  `install_qa_check` ones; #37's resolved env made them fire, and the
  last byte difference was a `PORTAGE_TMPDIR` boundary default fixed as
  a #37 follow-up. `porttest/splitdebug` now carries the oracle's own
  build-ids/`.debug` sha256s, `porttest/setuid` is 14384 B/binary again,
  `porttest/docs` ships `BIG.txt.bz2` with `<128 B` files plain, and the
  new `porttest/restrict-strip` (`RESTRICT=strip`) pins the inverse
  cell; the merge-time complement (`__dyn_instprep`) is now run on
  every merge from the resolved phase env. Allowlists narrowed to the
  one genuinely nondeterministic `porttest/setuid` build-id link race
  (real disagrees with itself). Plan: `docs/history/038_Packaging-transforms.plan.md`;
  evidence: `TEST/findings/l2.md` "#38 S0-S5".
- **FIXED 2026-09-13 (backlog #39) — incomplete gpkg metadata**
  (`l2-gpkg-metadata-members`/`l2-pkgindex-eapi-missing`/
  `l2-gpkg-dep-metadata-rewrite`/`l2-needed-elf2-format`). The
  install-phase metadata passes now match real: `IUSE` (always),
  `IUSE_EFFECTIVE`, the pre-transform `${D}`-walk `SIZE`, `*DEPEND`
  atom-use-dep evaluation + `:=` binding + `>=<libc>` injection,
  `PROVIDES`/`REQUIRES` from a `SonameDepsProcessor` port, the 6th
  `NEEDED.ELF.2` multilib-category field, and real's own sorted/
  translated `Packages` stanza (`EAPI`/`DEFINED_PHASES`/`REPO`/`MTIME`).
  L2 porttest is `hard=0 soft=0` with every `l2-gpkg-*` allowlist entry
  deleted (`l2-20260913T232955Z`). Evidence: `TEST/findings/l2.md`
  "#39".
- **FIXED 2026-09-13 (backlog #42, found in #38 S4) — `emerge` never
  pre-cleans `${PORTAGE_BUILDDIR}`.** `ebuild_phases::run_clean` (the
  real `clean` phase, `__dyn_clean`) now runs before every source build,
  after every successful `--buildpkgonly` package, and after every
  merge unless `FEATURES=noclean` (plus `merge_binpkg`'s pre-existing
  builddir removal for binary merges); `run_qmerge` stays clean-free
  like real `doebuild qmerge`. The #38 S4 instprep repro no longer wipes
  the builddir and is green (`TEST/logs/l2-instprep-20260913T222526Z`).
  Evidence: `TEST/findings/l2.md` "#42".
- **FIXED 2026-09-13 (backlog #40, via #39) — degraded consumer env**
  (`l2-consumes-portuale-env-degraded`): the `Packages` index now carries
  `EAPI`, so real Portage no longer defaults it to "0" and no longer
  exports the EAPI≤6 `DESTTREE`/`INSDESTTREE`/`PORTDIR`/`ECLASSDIR` into
  the merged vdb env; `pkg_pretend` runs and the `porttest/phases` log
  matches. Evidence: `TEST/findings/l2.md` "#39".
- **FIXED 2026-09-13 (backlog #43) — test-bed binpkg GPG check blocked
  the real-set cross-install** (`l2-binpkg-gpg-check`, found in #37 S4 /
  surfaced again by #38 S5): `TEST/layers/l1/consume.sh` drops the
  image's signed, different-revision catalyst gentoo binrepo before the
  `-k --getbinpkg` merge, so the merge considers only `$PKGDIR` + the
  installed state; portuale honours a per-binrepo `verify-signature`
  (`binpkg::GpgVerify::from_binrepo`, real `gpkg.py:792-819`) on fetched
  remote archives. Details: `TEST/findings/l2.md` `l2-binpkg-gpg-check`.

Fixed while building the bed: `l2-pkgindex-version-missing` (the
`Packages` header lacked `VERSION`, so real Portage under
`pkgdir-index-trusted` silently rebuilt from source) and
`l2-filesdir-symlink-missing` (`FILESDIR` linked to the ebuild's repo
`files/`, without which every `eapply` died); plus the harness-side
`metadata/md5-cache` for the `porttest` overlay, which since #41 C3 is
an L2-speed optimisation rather than a workaround -- both PMs resolve a
cache-less repo through their ebuild fallback, and `L2_CACHELESS=1
differential-test-bed/run/l2-portuale-builder.sh
differential-test-bed/atomlists/l1-porttest.txt` (from pmtest)
exercises that path (`l2-no-md5-cache-ebuild-fallback`).


---

## Part 3 — explicit non-goals / architecture boundaries

Standing decisions, not oversights.

- **`--autounmask-write`** and any config-*writing* autounmask mode
  (conflicts with "never writes config" — the read-only suggest/resolve
  half is shipped). Note `emerge --deselect` / `-C` / `--depclean` *do*
  write `world` / `world_sets` / the vdb now — those are user state the
  package manager owns, not `/etc/portage` config.
- **A real backtracking resolver** (see Part 2.A — listed there because it
  is the substantive gap, here because `agent-context.md` scoped it out for v1).
- **PyO3 / in-process FFI embedding** — would foreclose the
  two-sibling-implementations end state.
- **EAPI 0/1/2/3/4/6** — dead in this repo; the `portage-*` crates have no
  EAPI parametrization at all within the 5+ floor.
- **`bsd_chflags`** — `None` on non-BSD; portuale is Linux-only/musl-static.
- **RPM binary packages, repo syncing (`emerge --sync`), news items,
  GLSA/`@security`, GPG for sync/webrsync (`sync-*-verify-signature`)
  and for xpak (which has no signature mechanism at all),
  Prefix/cross-`ROOT` beyond
  the `ESYSROOT` distinction** — not in scope. (gpkg binpkg
  `.sig` signing/verification itself is shipped — see Part 2.E.)
- **xpak (`.tbz2`) binary packages for `mrg`** — out of scope. `mrg`
  targets the modern gpkg format, not full binary-format compatibility;
  xpak is the old format. The shared server-side binpkg reader happens to
  open `.tbz2`, so it may work incidentally on `mrg`, but it is never a
  tested or guaranteed `mrg` path (`emerge`/`ebuild` keep their own local
  xpak support, which is fully in scope and tested). See
  `docs/remote-merge.md` §1 / §14.
- **`equery` / `etc-update` / `dispatch-conf`** — separate tools,
  separate binaries. (`portageq` is the `portuale portageq` applet: every
  command.)
- **Directory merge traversal order** — sorted by filename for test
  determinism, not real `os.listdir()`'s arbitrary/OS-dependent order.
  `CONTENTS` line order carries no semantics portage itself relies on
  (unmerge re-sorts, `qmerge`/`qlist` sort on read), and determinism is
  worth more here than bug-compatible arbitrariness — see
  `ebuild_merge.rs`'s module doc comment.
- **Circular-dependency `--tree` nesting** — real's `[nomerge]` rows,
  duplicated nodes and row-counted `Total:` under a cycle. Portuale's
  tree model dedups by design (Gate G0.2); the flat cycle re-display,
  elementary-cycle enumeration and `large_cycle_count` trailer already
  match real (Part 2.A circular-dep entry, `cyc4a` pin). Decided
  2026-09-14 (D1 of `history/backlog_tier_5_and_2_sliced.opus.md`, former
  backlog #21).
- **Switching CLI option parsing to `clap`** — evaluated 2026-09-02,
  rejected. The parser (`pretend.rs`'s parse loop + `emerge_options.rs`
  tables) faithfully reproduces `emerge`'s `argparse` quirks that `clap`
  has no idiom for: optional values consumed only when they look like an
  integer (`--deep[=N]`, `--jobs[=N]`, `--backtrack[=N]`), `true_y_or_n`
  (bare / `=y` / `=n` / space `y`/`n`) vs `y_or_n` (required),
  `action:"append"` atom lists where each occurrence is itself
  space-split, `-pX requires an argument and can't be bundled`, and the
  exact real error strings. It also carries the
  recognized-but-unimplemented machinery (a real emerge option reports
  "not yet implemented in portuale", not "unknown"). `clap` would fight
  every one of these; ~1100 contract tests pin the parser, near-zero
  payoff. This applies
  to the **`emerge`/`ebuild` parsers only** — the new `mrg` applet
  (Part 2.H) is the deliberate counter-example and *does* use clap.

---


## Part 4 — distance to a drop-in replacement

portuale is a working package manager for the **happy path of operating
on one package (or a small dependency closure) at a time** — build,
merge, unmerge, world management, all real. The gap to a full drop-in is:

1. **Resolver depth (§A).** The `'backtrack` loop's architecture is in
   place (reconciles solvable slot conflicts, masks unsolvable ones,
   renders the notices, autounmask levels inside the loop, `||`-preference
   + slot-op-rebuild feedback). `dep_zapdeps`'s finer choice bins are now
   **done** (`all_available`/`all_use_satisfied` split, `unsat_use_*` with
   the bug-515584 unmask gate, `all_installed_slots`, in-bin
   upgrade-preference ordering, and the `other_*` bins + `allow_masked`
   two-pass return, shipped 2026-09-11, one shared probe + tie-break pair
   both languages —    `minimize_slots` and the `circular_atom` guard
   stay deliberate, documented cuts; the `conflict_downgrade`/
   `installed_downgrade` guards were carved to #35 and shipped
   2026-09-15). The backtracking
   search itself is **done** (2026-09-11, backlog #23: real's node-stack
   search with ranked one-node-per-choice masks, similar grouping,
   mask-step budget, `get_best_run`, and dead-end abandonment -- see
   `docs/history/023-oracle.md` and `what-this-proves.md`). What's
    left is depth on other pieces already built: the follow-ups that own
    the remaining resolver divergences (`#25` installed-nomerge
    instances for btnr -- #25 DONE-PARTIAL 2026-09-15: F-B3 fixed by R3b,
    F-B4 explained as cluster-A re-walk-abort residue, btnr still open -- `#24` `:=` rebuild for the a522084 `B-0`,
    `#36` closed 2026-09-14 (rescoped against the genuine upstream oracle: no selection gap, only the documented budget accounting);
    slot conflicts keep the standing informational exit 0 --
    reconciled explicitly under the #19 Slice-5 entry above, not
    flipped), and the `_serialize_tasks`
    frontier-timing at real-tree scale (L0 merge-order: 20 raw findings
    -- 19 after the B5 gnome-shell cluster-A explanation -- correct set /
    slightly-off sequence; the 025 B-series committed the trace harness
    and cut the count from 22 with parity 0.800 -> 0.817, residue
    adjudicated in `docs/history/025-tier2-closeout.deepseek.md` §11
    F-B1/F-B3/F-B4 and #25; after #25's R3e′ the L0 unexplained order
    count is 15). **#17 (F-B1) closed as a deliberate cut 2026-09-15**
    (D5 600s time box): one further lever (the R3b seed-sort fix ported
    to the complete-mode `@system` closure) verified zero L0 effect,
    confirming the residue is frontier drain-timing, not seed order --
    see `docs/backlog-tasks.md` #17 and `TEST/findings/l0.md` "## I".
2. **The Part 2 tails** — F's `--info` host-state
   half, G's brush re-pin, §J's `--solver=` real-tree bugs (E's fetch
   ordering and §J's notices/markers/doc cuts shipped as Tier-1
   slices). Each is one focused slice.

B / C / D are complete; F is substantially complete.
