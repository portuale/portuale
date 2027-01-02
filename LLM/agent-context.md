# Agent context: portuale, an independent Gentoo package manager in Rust

> **Read [`docs/charter.md`](../docs/charter.md) first.** Since 2026-11-07
> portuale is not a Portage fork, not a drop-in replacement, and Portage is
> not the oracle. Where an older paragraph further down still says
> "drop-in", "same behaviour", "mimic" or "oracle", it is a record of how
> things were done then; the charter wins. Dated "memory notes" and slice
> records are history and are not rewritten.

This file is the single entry point for (re)deriving where portuale
stands and what to do next: goals, hard constraints, architecture
decisions, the phase-execution/bash-backend findings, and pointers to the
live state and the open backlog. The session-to-session operating rhythm
is [`../AGENTS.md`](../AGENTS.md).

As with any settled decision below: if you disagree, say so explicitly
and re-open it, do not silently override it.

## Context

Portuale is a package manager for Gentoo, written in Rust. It started as a
reimplementation of Portage's `emerge` and `ebuild`; `mrg` was added later
as a second front end with the same role as `emerge` and extra features.
It is a **working package manager**: it resolves, fetches, builds, merges
and unmerges real Gentoo packages, and handles xpak and gpkg binary
packages.

The goal is a **healthy installation**: every package at the best version
the others allow, programs that keep working when packages go away, and
messages that say what is wrong and what to do (charter, "What counts as
correct"). Expected behaviour comes from the PMS, the EAPIs and the
Devmanual; where they are silent the owner decides. Portage is a teacher we
keep watching, and its output is a useful comparison, not a specification.
`emerge` keeps Portage's options with their meaning and intentions, and may
differ in build order and in messages. Portuale does not try to replace
Portage.

**EAPI floor**: in scope are ebuilds of EAPI 7 or newer (plus the experimental
EAPI 10-pre for `MASKED_USE`) and profiles of EAPI 5 or higher. The code still
accepts EAPI 0 to 9 (`crates/portage-dep/src/eapi.rs`), so an older ebuild
runs, but behaviour that exists only below the floor is not a bug and need not
be ported. See `what-this-proves.md` for the places this precedent is invoked.

## Team structure

Rust code only; there is no Python team to stay in sync with. The old
"shared suite for two implementations" arrangement ended when the Python
reference copy was removed (2026-09-15). The black-box suite lives in the
sibling repository `../pmtest` and is kept in part as a way to support
Portage's own development.

## Hard goals

1. **Healthy installs.** The five properties of the charter (dependencies
   hold, order is legal, packages are as new as possible, removal does not
   break running programs, messages help). Each should be checked by a
   program; `pmtest`'s `health_checker.py` covers 1, 2 and 4 so far.
2. **Fast.** A compiled language should show in speed, proven by
   measurement (`pmtest/bench/`, `docs/performances-tuning.md`), not assumed.
3. **Minimal-system friendly.** The binary should run on a minimal Linux:
   static musl build, no dynamic runtime dependencies, no assumption of
   glibc or a package manager being present. Prefer pure-Rust dependencies.
4. **Black-box tests in Python.** Tests drive the CLI by subprocess, not
   Rust internals (`../pmtest`), so they stay neutral to the architecture.
5. **Readable by humans.** English comments and docs, small functions with a
   well-defined behaviour; a change that adds features and removes code
   beats one that only adds code (charter, "How the code must look").

## Open / deliberately undecided

- **Portage-copying code is removed gradually**, only after a check proves
  portuale does at least as well without it. Until then it stays.
- **`mrg` solvers**: `mrg` may have several, is not conditioned by `emerge`,
  and may share crates with it. Not designed yet.
- **Unserializable dependency cycles** (charter 2a): the explicit
  `--cycle-break=y` transient build (Portage 3.0.84) and the automatic
  bootstrap both exist; the resolver reports a cycle when neither applies.
- Do not pick an architecture that forecloses a standalone tool; in-process
  FFI embedding (e.g. PyO3) is out.

## Scope

1. **Core library**: version comparison, atom/dep parsing and matching,
   config resolution, dependency graph.
2. **`emerge` and `ebuild` executables** (and `mrg`): dry-run resolution
   (`--pretend`, `--json`) and real execution: ebuild phases, filesystem
   merge / unmerge / package / config, binpkg build and merge, the parallel
   build scheduler, world-file management. See "Real ebuild phase execution
   + filesystem merge" below and `what-this-proves.md`.

### `emerge`/`ebuild` binary shape

Ship `emerge` and `ebuild` as **one multicall binary** (busybox-style),
dispatching behavior based on `argv[0]` via symlinks/hardlinks pointing at
a single executable. This is both a good minimal-Linux fit (one static
binary, no duplicated code) and compatible with tooling that
invokes `emerge`/`ebuild` by name directly. **Shipped**: `crates/portuale`.
A bare `portuale` (or `portuale --help`/`-h`) lists the applets with a
one-line description and exits 0; an unrecognized applet name still
errors. `emerge --help` is a grouped tour of every action/option portuale
implements (`pretend.rs`'s `HELP_TEXT`, pinned by the contract suite).

## Where the tests live

Since `f982876` (2026-09-18) the test suite is **not in this tree**. It
lives in the sibling repository `../pmtest`, which exists to test and
compare several package managers against the same harness, portuale
being one entry in its `managers/managers.yaml` registry
(`PMTEST_PM=portuale` is the default). Its own `USAGE.AGENTS.md` is the
operating manual; read it before running or changing anything there.

| Was, in this tree | Is now |
|---|---|
| `tests/` | `../pmtest/pytests-contract-suite/` |
| `fixtures/` | `../pmtest/fixtures/` (this tree's `fixtures` is a symlink to it) |
| `TEST/` | `../pmtest/differential-test-bed/` |
| `python/*_harness.py` | `../pmtest/python-harness/` |
| `bench/` | `../pmtest/bench/` |
| `scripts/primitive_tree_differential.py`, `scripts/portage_repin_review.py` | `../pmtest/scripts/` |

**Older prose in this repo's docs still spells the old paths** — a
`TEST/findings/l2.md` citation in a record of past work means
`../pmtest/differential-test-bed/findings/l2.md` today. Those records are
history and are not rewritten; this table is the map.

`fixtures/` moved too (`335543e`), but reads the same from here: it is
now a **symlink to `../pmtest/fixtures`**, gitignored, so the ~55 Rust
`#[cfg(test)]` reads that resolve it through a compile-time
`CARGO_MANIFEST_DIR/../../fixtures` path keep working and `cargo test`
still needs no second checkout — it needs the sibling repo. There is one
copy and it is pmtest's: **every new or corrected fixture is added
there**. A missing or wrong tree fails loudly rather than quietly
testing less, on both sides: `fixtures_tree_is_the_pmtest_checkout`
(portage-repo) and the `_require_fixture_tree` session fixture in
pmtest's conftest check the symlink resolves *and* that what it points
at really is the fixture tree.

`3rdparty/` is the one thing that stays here (pmtest keeps a separate
`3rdparty/` of its own for its harness checkouts) — it is where the
pinned Portage checkout lives (the `PORTUALE_PYTHON_HELPERS=real`
oracle and the fixture-generator / re-sync source since #326 S2–S7; the
gpg test keyring the signing tests use is vendored in pmtest's own
fixture tree, `fixtures/helpers/gpg-keyring/`). The two repos therefore
expect to sit next to each other.

pmtest never builds against a stale binary: every run rebuilds the PM
from the `repo` in its registry entry. Nothing in pmtest is edited to
make a PM pass — a red is fixed in the PM, an accepted divergence is
recorded in `../pmtest/differential-test-bed/compare/known-divergences.yaml`.

## Test/benchmark harness architecture

- For pure-library-level parity (versions, atom parsing, etc.), define a
  neutral **CLI test-harness binary** on each side (not the real product
  CLI) exposing the library surface as subcommands, with an identical
  argv/output contract between the Python and Rust harnesses.
- For `emerge`/`ebuild`, black-box test against the **real CLIs directly**
  (with symlinks set up in the test `PATH` so multicall dispatch is
  exercised as in real usage), since they're in scope as actual products,
  not just internal library surface.
- **There is no second copy of the resolver.** Until 2026-09-15 a Python
  reference (`python/emerge_pretend_reference.py`) mirrored every
  `emerge --pretend` slice and the contract suite asserted Rust == Python;
  it proved agreement with a portuale-authored copy, not with Portage,
  and was removed (`history/second_python_copy_removal.md`, in git history).
  Expected behaviour now comes from the charter (PMS, EAPIs, Devmanual,
  the health properties)
- The harness needs **two modes**:
  - *Correctness mode*: one operation per process invocation, pytest-driven,
    exhaustive edge cases.
  - *Benchmark mode*: batch input (many operations per single process
    invocation) to avoid fork/exec overhead dominating the measurement.
- Benchmark data: a **real, vendored Gentoo tree snapshot** (not purely
  synthetic stress data) — realistic scale and distribution of versions/
  atoms/deps. `pmtest/bench/extract_snapshot.py` refreshes
  `gentoo_snapshot.json` against a live tree using Portage's
  `portage.versions.pkgsplit` as the authority.
- CI gates on both: the correctness suite must pass, and the benchmark
  suite must not regress over time.
- Rust CI also gates on a **musl static build** smoke-tested inside a
  minimal (`scratch`/busybox-level) container.
- **Container-based real-system differential test bed**
  (`pmtest/differential-test-bed/`, see its own `README.md` and
  `history/real-world-testing.md` (git history)): runs portuale
  *and* Portage's `emerge` against a pinned real Gentoo tree inside
  throwaway `podman` containers and diffs the results. **L0**
  (`differential-test-bed/run/l0-resolver.sh`) — `emerge -pv` for ~120 real atoms
  (firefox, plasma-meta, `@world`, …), comparing merge lists / USE /
  order / errors / exit codes. **L1**
  (`differential-test-bed/run/l1-merge-from-binpkg.sh`) — both PMs merge an identical
  prebuilt binpkg set into a fresh `/` and the resulting filesystem + VDB
  snapshots are diffed. It is **live and exercised** — the only check
  that catches resolver / merge-path regressions at real-tree scale (the
  fixture-based pytest contract suite cannot). The fixture-oracle bed
  (`differential-test-bed/run/l0-fixture-oracle-all.sh`) covers the same
  ground per-fixture with Portage oracles — it caught backlog #54. Needs the
  `localhost/test-portuale:latest` image
  (`sudo differential-test-bed/create-container.bash`, run from pmtest).
  It is **slower and heavier** than the pytest/`cargo test` pass, so it
  is not part of every slice's verification — but running L0 (and L1
  where merge behaviour changed) is **advisable periodically, and
  especially after a big merge from another branch or a change to the
  resolver / merge-order / phase code**, to confirm nothing regressed at
  scale. Findings go in `differential-test-bed/findings/`; adjudicated
  non-bugs in `differential-test-bed/compare/known-divergences.yaml`. **L1 must run *with* the portage
  upgrade** (do not pass `L1_SKIP_PORTAGE_UPGRADE=1`) — the image's base
  portage predates the VDB consolidated `metadata` file portuale mirrors,
  so skipping the upgrade makes every merged package show a spurious
  `metadata` finding. Last clean full runs (`2026-09-09`): L0 clean
  96/120 / parity 0.800 (the 24 divergent are merge-order timing or the
  parked backtracking-disclosure); L1 porttest 0 hard findings after the
  16-commit director/solver/regen/binpkg merge.

## Ownership

The owner decides ambiguous option semantics and anything the PMS, the EAPIs
and the Devmanual leave open. Options are rarely added or removed. The
`pmtest` suite is shared by design (it tests several package managers); no
one narrows it to make a pass, a red is fixed in the package manager and an
accepted difference is recorded in
`../pmtest/differential-test-bed/compare/known-divergences.yaml`.

## Current state

portuale is a **working package manager**, used on real systems. It
resolves, builds, merges, unmerges, and manages the world file for real
Gentoo packages, with real ebuild-phase execution and real filesystem
mutation. The `--pretend` resolver is compared with Portage's `emerge` at
real-tree scale (pmtest's differential bed, L0: ~120 real atoms, 96/120
byte-identical plans at the last full run; L1: filesystem+VDB merge
comparison, clean), and its plans are checked against the charter's
properties by `pmtest`'s `health_checker.py`.

For the authoritative, cited-source record of every shipped capability
read **[`what-this-proves.md`](what-this-proves.md)** (the living
per-slice ledger) and `git log`. portuale's version number tracks the
Portage release it ports — see "Version numbers" in
[`docs/CONTRIBUTING.md`](../docs/CONTRIBUTING.md). The per-slice "current state" narrative
that used to live here is snapshotted in `history/agent-context-current-state-2026-09-10.md` (deleted
2026-10-03; git history).

**2026-10-11 #336 note (readability refactor, done):** the files were
split by topic (`crates/<crate>/src/<area>/…`, plan
`plans/2026-10-10-split-map.md`), functions with more than five
parameters take one `<Fname>Args` struct, and code comments are short:
long context, Portage citations and history now live in
[`code-notes/`](code-notes/INDEX.md), one notes file per source file.
Paths written before 2026-10-10 may predate this: see
[`renames.tsv`](renames.tsv). Humans start at `docs/architecture.md`.

**2026-10-03 close-out note:** the per-batch plans (`batch-2026-09-21` …
`batch-2026-10-02`), the per-phase plans and `docs/history/` were deleted
and condensed into the skills `portuale-slice-delivery` and `portuale-oracle-probing` (source archived as `lessons-of-backlog-ops-2026-10-03.md`)
(how to work: oracle method, gates, beds, numbering — **read it before any
slice**) and the archived `recap-of-backlog-ops-2026-10-03.md`
(per-item status/residue/cuts). No batch is live; everything in the
09-21 → 10-02 batches shipped or was filed with a number in
`backlog-tasks.md`. The runbook those batches shared (paired branches
and worktrees, commit per slice, `--no-ff` merge, Z0 baselines, merge-path
gate, bed queue) is summarised in the lessons file; the stale-artifact
trap (`cargo test` does not relink `target/release/portuale`; run
`cargo build --release -p portuale` first) is there too.

**2026-09-12 memory note:** backlog #24 (slot-operator rebuild undo
path, S1–S7) is **closed** — the rebuild is a walked graph node, the
`_eliminate_rebuilds` undo and the `_slot_change_probe` slot-move
detector are in, L0 is regression-free, and the v2 residue
(`#24b`–`#24f`, `IUSE_EFFECTIVE`, `--rebuild-if-*` through the same
path) is filed in `scope-backlog.md` §A with its upstream tests. The
one open judgment call (G0.4's S4 acceptance bar, `024-S4-review.md` D-1, in git history)
is recorded in `024-oracle.md` §"Verdict" (git history), awaiting the
owner.

**2026-09-13 memory note:** backlogs #37 (build-phase env completeness)
and #38 (packaging transforms: `dostrip`/`splitdebug`/`docompress`) are
**closed**. #37: `emerge`/`--resume`/`--buildpkgonly` run every ebuild
phase with the resolved config env (`portage_profile::phase_environ`:
implicit USE, resolved `FEATURES`/`PORTAGE_FEATURES`, multilib vars,
`SLOT`/`PORTAGE_REPO_*`, `SOURCE_DATE_EPOCH`), and the Rust execution
gates read the resolved `FEATURES`. #38: Portage's `install_qa_check`
gates fire on every source path, the transform output matches the
portage-built sibling (including the oracle's own `.build-id`/`.debug`
bytes; the only residue is Portage's own `setuid` link nondeterminism), and
`ebuild_phases::run_instprep` runs the merge-time complement on every
source and binary merge. L2 porttest is green from a
clean run with the `l2-bpkgonly-env`, `l2-gpkg-dostrip-splitdebug` and
`l2-gpkg-docompress` allowlists gone (evidence: `TEST/findings/l2.md`
"#38 S0-S5"; plans `037_Build-phase-env-completeness.plan.md` and
`038_Packaging-transforms.plan.md`, in git history). The L2 real set's next
blockers are **#39** (gpkg metadata/`Packages` index, incl. the
install-time `*DEPEND` rewrite) and the test-bed GPG check
(`l2-binpkg-gpg-check`, backlog #43) — not env or transform parity.
Backlog #42 (`emerge` never pre-cleans `PORTAGE_BUILDDIR`, found in #38
S4) is **closed too**: `ebuild_phases::run_clean` runs the real `clean`
phase before every source build, after a `--buildpkgonly` package, and
after a merge unless `FEATURES=noclean` (Portage's `EbuildBuild.
_start_pre_clean` + `dblink.merge()`'s tail); `run_qmerge` stays
clean-free like Portage's `doebuild qmerge` (evidence: `TEST/findings/l2.md`
"#42").

**2026-09-13 (later):** #43 (binrepo `verify-signature` + the bed's
gentoo binrepo) and #39/#40 (gpkg metadata completeness; the archive's
`IUSE`/`IUSE_EFFECTIVE`/`SIZE`/`PROVIDES`/`REQUIRES`/6-field
`NEEDED.ELF.2`/rewritten `*DEPEND`/`Packages` `EAPI`+`REPO` now match
Portage) are **closed** — the L2 porttest track is `strict hard=0 soft=0`
on every archive pair with all `l2-gpkg-*` allowlists deleted
(`l2-20260913T232955Z`, `TEST/findings/l2.md` "#39 / #40"). **#29 is
closed 2026-09-14**: the L2 real set (`l1-merge.txt`,
`TEST/logs/l2-20260914T032915Z`) is green both directions
(cross-install direction A 0 hard / 0 unexplained, control 0/0).

**L3 (#30) is in progress 2026-09-14.** Harness shipped:
`TEST/run/l3-source-parity.sh` + `TEST/layers/l3/build-and-merge.sh` +
`TEST/atomlists/l3-{smoke,core,system}.txt`; full-tree snapshot with
`SNAPSHOT_PRUNE`, `diff.py --layer l3 --tolerate-payload`, metrics JSON.
The portage-vs-portage control pair is **0 unexplained on `l3-smoke`**.
The candidate run surfaced four producer classes: the sub-slot
self-collision (`find_collisions` given the full `slot/sub_slot`) and
the "second `FEATURES=` in one make.conf replaces for real, stacks for
portuale" semantics are fixed with Rust tests; the ncurses `OWNER 1:1`
vs `0:0` and the saved-env accumulation (`A`/`RESTRICT`/stray locals)
are filed with repros in `TEST/findings/l3.md`. Per the S4 stop rule,
`l3-core` (344 ebuilds) and `@system` (368) are not started until those
two are fixed.

**2026-09-15 memory note:** backlog #46 (md5-cache validation) is
**closed**. The read path now validates a present `metadata/md5-cache`
entry the way Portage's `_pull_valid_cache` does (`portage-repo::md5_dict`:
`_md5_`, EAPI, `_eclasses_` -- pairs for the pregen cache, triples for
the depcachedir) and falls through to the depcachedir/depend-phase
rungs on a reject; no provider returns it as-is, an ebuild-less entry is
trusted, and a provider failure never falls back to stale data. All 565
committed fixture entries were regenerated with Portage's `egencache` first
(byte-identical to `portuale emerge --regen`), the 21 deliberately
cache-less ebuilds stay cache-less, and the guard
`test_committed_fixture_md5_cache_entries_match_their_ebuilds` keeps
them valid. L2_STALECACHE=1, the #49 fixture-oracle stale case, the L0
image audit (gentoo 0 stale) and L1 porttest are green. Detail:
`history/05.046-metadata_md5-cache.opus.md` (git history),
`TEST/findings/l2.md` S0-S4, `docs/on-disk-caches.md` §2.

**2026-09-15 (later) memory note:** backlog #55 (GLEP 82
`layout.conf` `cache-formats`) is **closed**. The key is resolved on
`RepoConfig` with Portage's rule (lowercase + split; empty -> auto-detect
`md5-dict` then `pms`), and the read path honours it: the pregen
`metadata/md5-cache` rung is used only when the first **known** format is
`md5-dict` and `FEATURES=metadata-transfer` is absent (Portage's
`porttree.py:322`); otherwise `repo_aux_metadata` goes straight to the
depcachedir/depend provider, and `mrg-director`'s `Md5Cache::category`
lists `*.ebuild`. `--regen` follows `egencache`'s writer targets -- it
skips a `pms`-only repo with a message and exit 1 instead of writing the
wrong directory. The one narrowing: no `pms` reader exists, so a
`pms`-first repo takes the depend-phase fallback (same metadata as Portage
reads from a valid `pms` cache; slower, not different). Container oracle:
`TEST/findings/l2.md` "## #55 S0" (cells a-h, run
`c55-20260915T172758Z`); L0 after the change is byte-identical to the
pre-change baseline (clean 100 / parity 0.833). Detail and decisions:
`history/07.55-layout_conf_cache_formats.opus.md` (git history).

For what is **genuinely still open** — Portage behaviour not ported
to either side, the deliberate cuts, the standing non-goals — see
**[`scope-backlog.md`](scope-backlog.md)** (Part 2 = remaining work,
Part 3 = non-goals). Keep that file current when a slice closes an entry.
When scoping the next slice, re-ground candidates in current code
(`what-this-proves.md` / `git log` / the source), never in a stale list.

### Reference material

- `3rdparty/devmanual/` — a local checkout of the Gentoo devmanual
  (`function-reference/`, `tools-reference/`, per-phase
  `ebuild-writing/functions/*/text.xml`; pinned in `3rdparty/repos.toml`).
  Ground ebuild-helper (`doins`, `dodir`, `insinto`, …) or phase-ordering
  semantics against it.
- `LLM/reference/` — host setup and background notes (the local distfile
  mirror, related Rust Portage projects, the prompts behind
  `docs/cleanroom/`).

## Real ebuild phase execution + filesystem merge

Live. `ebuild <file> install|merge|unmerge|package` and non-`--pretend`
`emerge <atom>` / `--getbinpkg[only]` / `--buildpkg[only]` / `-C` /
`--depclean` / `--prune` / `--config` / `--deselect` / `@set` all run
real ebuild phases (via `brush` over unmodified `bin/*.sh`) and mutate
the filesystem + VDB for real — `crates/portuale/src/{ebuild_phases,
ebuild_merge,ebuild_unmerge,ebuild_package,emerge_build,emerge_getbinpkg}.rs`.
Real eclass `inherit()`, real `SRC_URI` fetch (Manifest digests,
`mirror://`, `RESTRICT`), real `CONFIG_PROTECT` / preserve-libs /
`env_update` / `os.lchown`, `emerge -jN` parallel scheduler +
`--load-average` + build-log capture, `--keep-going`, `--resume`.
`app-arch/unzip`, `sys-fs/fuse`, `app-arch/xz-utils` live-verified end
to end. Per-feature cited-source detail + v1 cuts:
`what-this-proves.md`; what is still missing: `scope-backlog.md` Part 2.
The prior per-slice narrative of this section is in
`history/agent-context-current-state-2026-09-10.md` (git history).

### Merge-path safety gate (mandatory)

Any change that touches the merge path — `crates/portuale/src/ebuild_merge/`
(particularly `merge_tree` in `tree.rs`: file-writing branches, collision
handling, vdb writes), the ordering around it in
`crates/portuale/src/emerge_build/` and `emerge_getbinpkg.rs`, or the
unmerge half in `ebuild_unmerge.rs` — must
be verified by a **successful test merge of `sys-libs/glibc` and
`app-shells/bash`** before the slice is considered done, in addition to
the normal verification pass. These are the two packages whose running
files every process on the system maps: a wrong write there does not
fail cleanly, it kills live processes. The bed cell is pmtest's
`differential-test-bed/atomlists/l1-merge-gate.txt`, run with
`L1_CONSUME_REINSTALL=1` (it forces `--reinstall-atoms`, so both PMs
re-merge the already-installed pair over their own running container):

```sh
# from ../pmtest; reuses glibc+bash from the shared pkgcache
L1_SKIP_BUILD=1 differential-test-bed/run/l1-merge-from-binpkg.sh differential-test-bed/atomlists/l1-merge-gate.txt
L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1 \
  differential-test-bed/run/l1-merge-from-binpkg.sh differential-test-bed/atomlists/l1-merge-gate.txt
```

The pair is built by Portage and reused (owner, 2027-01-02): drop
`L1_SKIP_BUILD` only when the pkgcache lacks it, after a Gentoo repo, Portage
or bed image update, or when the owner asks for a full rebuild.

Both runs also check the installed state after the merge against charter
properties 1 and 4 (`health_checker.py --installed`, before and after, backlog
#687): the run exits 1 when portuale's merge introduced a failure.

**Evidence file (new convention, plan 02.493):** a branch that touches those
paths records its gate result in `LLM/evidence/merge-gate-<branch>.md`
(`/` in the branch name becomes `-`), naming a `sys-libs/glibc` and an
`app-shells/bash` merge result. `LLM/tools/pair_check.sh` (run by
`LLM/tools/gate.sh`) fails a merge-path diff without that file. Older gate
results sit inside slice evidence files and are not retrofitted.

The third invocation below is required for any change to the **unmerge**
half of the merge path (`remove_contents`, the replace loop): it
re-merges with `INSTALL_MASK` set to documentation trees only, so both
PMs delete real files on the live container and the diff sees deletions
(backlog #358; without it a file one PM deletes and the other keeps is
invisible, and the reinstall gate re-merging identical images drops
nothing anyway):

```sh
# from ../pmtest
L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1 L1_CONSUME_INSTALL_MASK="/usr/share/doc /usr/share/info /usr/share/man" \
  differential-test-bed/run/l1-merge-from-binpkg.sh differential-test-bed/atomlists/l1-merge-gate.txt
```

The gate runs with **no Portage checkout**: every phase helper is
native since #326 S2–S7 (the `portuale-python` dispatcher,
`chmod-lite`, `filter-bash-environment`, the gpkg/xpak writers,
`doins`, the xattr helpers), and `has_version`/`best_version` go
through the vendored `bin/portageq-wrapper` shim, which execs the
native `portuale portageq` (feat#157 S6). The old death — an opaque
`has_version: unexpected portageq exit code: 127` in `pkg_preinst`
(backlog #151), from when `ebuild_phases::bin_dir()` served the
portage-importing bin helpers (`portageq-wrapper`, `portageq`,
`ebuild-pyhelper`) only from that checkout, never from the vendored
`bin/` — is gone with it. The checkout (`3rdparty/portage` in the
portuale checkout under test, gitignored) is now only the
`PORTUALE_PYTHON_HELPERS=real` oracle and the fixture-generator /
re-sync source. The L1 runner still pre-flights it
(`portuale_phase_helpers_preflight`), but only in `real` mode, exiting
2 with `!!! [preflight] …` before any container starts; a fresh clone
or a worktree without the checkout runs the gate as-is. Only an
oracle run needs `./3rdparty/setup.sh portage` in that tree, or
`PORTUALE_PORTAGE_CHECKOUT=…` (the L1 container mounts `$PM_REPO` only,
so it must point under it).

This rule exists because of backlog #96 (2026-09-20): `merge_tree` wrote
regular files with `std::fs::copy`, an in-place `O_TRUNC` rewrite of the
existing inode. `ETXTBSY` protects a running *executable* (the merge
aborts), but an mmap'd *shared library* opens for write fine — so
portuale's `sys-libs/readline` merge rewrote `libreadline.so.8.3`
underneath every running `bash` and all of them segfaulted
(`_rl_forward_char_internal`), while a `glibc` merge would have taken
down every process. Portage's `movefile` never touches the old inode
(`os.rename` same-device, copy-to-`#new`-then-rename cross-device); the
fix ports exactly that (see the #96 entry for the full evidence chain and
the regression tests). When adding a new file type to `merge_tree` (or a
new merge driver, e.g. remote/`mrg`), state in the commit message why the
old inode is never written to.

### What "install a package into the filesystem" actually is

Splits into two separable pieces, grounded in Portage's Python source (still
useful orientation even though both are now shipped):

1. **Phase execution** — shelling into a bash interpreter to run the real
   ebuild phase functions in order: `pkg_pretend` (always) → `pkg_nofetch`
   (restricted packages only) → `pkg_setup` (always) → `src_unpack` →
   `src_prepare` → `src_configure` → `src_compile` → `src_test` (source
   builds + tests enabled) → `src_install` (source builds) →
   `pkg_preinst`/`pkg_postinst` (if defined) → `pkg_prerm`/`pkg_postrm`
   (already-installed only) → `pkg_config` (user-requested only) →
   `pkg_info` (always). This calling-order table is documented per-
   function in `3rdparty/devmanual/ebuild-writing/functions/`.
   The devmanual also has `function-reference/` and `tools-reference/`
   covering the ebuild-helper commands (`doins`, `dodir`, `insinto`,
   etc.) used inside those phases.

2. **The vdb merge** — copying `${D}` into `${ROOT}` and recording
   `CONTENTS` under `/var/db/pkg/...`. Portage's implementation:
   `dblink.merge()`/`treewalk()`/`mergeme()` in
   `lib/portage/dbapi/vartree.py` (~6500 lines). Module-level `merge()`
   (`vartree.py:6231`) forks a `MergeProcess` that calls `dblink.merge()`
   (`:5958`) → `treewalk()` (`:4191`) → `mergeme()` (`:5323`, the actual
   copy loop, via `portage.util.movefile.movefile`).

   The Python orchestrator tying both together is `doebuild()`
   (`lib/portage/package/ebuild/doebuild.py:768`): for `mydo == "merge"`
   it runs the `install` phase via `spawnebuild()` (`:1592-1623`) and
   only calls `merge()` if that succeeds; `qmerge` skips straight to
   `merge()` assuming `install` already ran; a bare `install` just runs
   the phase without merging. Env setup (`D`, `S`, `WORKDIR`, `T`,
   `FILESDIR`, `EBUILD_PHASE`, `PORTAGE_BUILDDIR`, etc.) happens in
   `doebuild_environment()` (`:381`).

### The bash-execution backend (resolved)

Ebuild phases run bash. The choice was system `bash` vs an embedded
Rust bash (`reubeno/brush`). Outcome:

- **`ebuild --shell bash|brush` / `emerge --shell bash|brush`** select the
  backend explicitly (system-bash subprocess `_doebuild_spawn()`-shaped,
  vs embedded `brush_core::Shell`). **The default is `bash`** — brush's
  `declare -f` used to corrupt real eclass functions with redirected
  here-docs (`toolchain-funcs`), breaking `emerge <atom>` for compiled
  packages. The fixes are staged and in the pin (re-pinned 2026-11-15 to
  upstream `6a688f19`: fixes 02 and 04 carried plus fix 05's regression
  test, fixes 01 and 03 landed upstream as #1416/#1276 and 06's `export`
  half as #1564, fix 05's implementation superseded by upstream #988),
  but flipping the default back to brush stays a separate owner decision
  until the upstream PRs land and backlog #94's remaining
  `declare`/`local` half upstream
  ([#1280](https://github.com/reubeno/brush/pull/1280)) is in; brush
  remains opt-in and static-musl-friendly.
- Upstream brush bugs found running real phases (all fixed on per-bug
  `fix/*` branches, staged for upstream, carried in the pin): brace-less
  function definitions — **merged** as
  [#1274](https://github.com/reubeno/brush/pull/1274); here-tag tokenizer
  corruption — **merged** as
  [#1416](https://github.com/reubeno/brush/pull/1416); `declare -f`
  here-document serialization (incl. quoted tags, still carried);
  a pipeline-function-stage deadlock — **merged** as
  [#1276](https://github.com/reubeno/brush/pull/1276); a `source` parse
  error exiting the caller (still carried, POSIX-aware); and
  IFS-dependent brace expansion (whose implementation upstream's own #988
  superseded — only its regression test is still carried). The pin is a
  **thin `vivo75/brush` fork** =
  upstream `main` + the three still-carried fixes (`docs/brush-pr/`),
  merged from upstream periodically; drop the fork once the PRs land.
- `rusty_bash` was ruled out (not an embeddable library).

**[`brush-pin.md`](../docs/brush-pin.md) is the source of truth for the current
pin, the staged fixes, and the re-pin checklist.**

## How portuale actually runs, session to session

The session-to-session operating rhythm — the "next slice" workflow, the
oracle/fixture/test rules, the full verification pass, and the
commit/push rules — lives in **[`../AGENTS.md`](../AGENTS.md)**. Read it
before scoping or implementing a slice.

## How to use this doc

"Context" through "Ownership", "Real ebuild phase execution", "What
'install a package' actually is", and "The bash-execution backend" are
settled, citation-backed decisions/findings — not things to re-derive.
"Current state" is a pointer to the live records (`what-this-proves.md`,
`git log`, `scope-backlog.md` — keep that one current). For brush, check
the live `reubeno/brush` state against `brush-pin.md`. If something here
conflicts with current reality, or a genuinely open decision isn't
covered, ask before proceeding rather than assuming.
