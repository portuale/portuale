# Coordinator plan — the 2026-12-05 backlog batch (13 plans, 3 lanes)

Status: proposed (written 2026-12-05 from the 13 plans' `## Execution facts`
and `## Gaps left open` sections and the lessons in `coordinator.md`).
Audience: the coordinator agent. Read `coordinator.md` first (roles, briefs,
STOP protocol, traps); this file only fixes what is specific to this batch.
Plans are cited as `LLM/<name>` because they are moved into
`portuale/LLM/` in one atomic step before the batch starts.

## 0. Owner decisions already taken (do not re-ask)

- Plans `03.*` were renamed `02.*` (the entries stay in Tier 2): there is no
  "move entries to Tier 3" task any more.
- #990: option (b), keep Portage parity (Portage 3.0.83 records no world atom
  after a failed `pkg_postinst`). No behaviour change; the plan was rewritten
  to evidence + test name/docstring + code notes + close.
- One shared integration branch for the merge-path gate: 987 and 989 land
  together and one glibc+bash gate covers both.
- Agent plans run as one serial lane; max three agents alive at any time.
- Agent types are the Claude Code ones (see §3).
- Alpine 3.25.0 (Rust 1.100.x) is adopted immediately and the supported Rust floor is 1.98.1 for everyone (lanes A, B, C alike). The edits (`musl/Containerfile`, `Cargo.toml`, `AGENTS.md`, `docs/CONTRIBUTING.md`) are already in the portuale working tree, uncommitted; Step 0b (§1) commits them as one commit before any lane worktree is cut; 1005 T2 only verifies. ponte's `rust-version` is left as is (it depends on the proto crate by path).
- Commit grant (G): DONE. Only the COORDINATOR commits; agents never commit (see `coordinator.md`).

Owner decisions of 2026-12-05 (taken after the plan review; the plans carry them as `[DECIDED 2026-12-05: ...]`):

- 987: an installed copy in ANOTHER slot may satisfy the dependent's atom exactly as Portage (`_select_pkg_from_installed`): met iff some installed instance meets the full atom; `dev-libs/bad` is met by any slot, `:2` / `:0/2` is not. The widening is confirmed.
- 989: owner not asked; defaults kept (banner measures from the failure; shared glibc+bash gate with 987), marked 'default, owner may overrule'.
- 1002: no per-certificate quota (Task 2 dropped), no per-address rate limit, #1004 closes 'decided: not implemented, no code'; #1003 documentation only (both sockets always enabled; no `server.rs`/`main.rs` change), closes 'documented'; revocation docs kept (short-lived certificates, 30 days default). The plan changes no `.rs` file.
- 1005: do NOT build `tls_client` in the musl gate.
- 880: `-sN` follows the original crossdev's meaning and the libc-headers step is added (Task 3 decided, not blocked).
- 968: `--tries 0` stays unlimited and the Portage quirk goes to `LLM/portage-quirks.md`; `--timeout` is STRICT (plain decimals greater than zero; refuses `inf`, `nan`, `0`, negatives, `2_5`, spaces, `1e1`; decided difference from Python `float()`); dirmngr timeout lines written in Task 1; #975 = stream the hash with the existing 64 KiB verifier (no new loop).
- 993: `resize` from any authenticated client; `subscribe_events` takes the optional `job` filter (server side); the stream carries only job-state events (residue for portuale structured events and frames, number assigned at close-out); forced `kill` is REFUSED while the job is in a merge, with `ProtocolError::Refused { reason }`. How the agent detects the merge is found by the new S0 `993 T0` (portuale `PORTUALE_EVENT_FD` phase events are the candidate); no reliable mechanism = STOP and ask.
- 995: root shell allowed over TCP/mTLS too; `input`/`answer` from other connections get `Busy` while attached; `resize` stays open.
- 997: a non-existent absolute `EPREFIX` does not stop the agent; the allowlist file may narrow options inside a row (`Validated` gains `options`; ponte left as is, impact recorded); sestante jobs take typed options like `emerge` unless they change the command (`user_extra` threaded).
- 998: unchanged.

## 1. Preconditions (check, stop if false)

1. The 13 plans are in `portuale/LLM/` (atomic move done by the owner). If
   not, STOP and ask; do not copy them yourself.
2. Both repos clean on the same branch (`backlog/978-observability-resolve` at
   the time of writing; re-read `git branch --show-current`). Record both
   tips as the **base**.
3. `sh LLM/tools/check-work-space.sh`; `df -h /home /var/tmp` (≥ 80 GB free
   on `/home` for three worktrees, ≥ 25 GB on `/var/tmp` for one gate).
4. Baseline: names of the failing tests (if any) of the last gate, recorded in
   `.superpowers/sdd/batch-1205/baseline.md` (compare by name, never by count).
5. `git worktree list`: only the planned worktrees exist; remove stale ones
   only if clean.
6. Next free backlog number: `grep -nE '^[0-9]+\. \*\*' LLM/backlog-tasks*.md`
   across every tier (the plans saw #1009 free and sestante said > #1008; trust the
   scan, not them).

### Step 0b: base preparation (mandatory, before any worktree)

The Alpine 3.25.0 / Rust 1.98.1 edits exist only as UNCOMMITTED edits in the
main portuale checkout: `musl/Containerfile`, `Cargo.toml`, `AGENTS.md`,
`docs/CONTRIBUTING.md`. A worktree cut from the branch tip does not carry them,
so 1005 T1 would sit on `alpine:3.24.1` and 1005 T3 (green on 3.25.0) would
fail. Therefore, after the preconditions and BEFORE cutting any lane worktree:

1. `git status` in the main portuale checkout. Expect exactly those four files
   plus unrelated edits of the owner (at the time of writing
   `crates/portuale/src/portageq/monitor.rs` and
   `crates/portuale/src/progress.rs`; anything else `git status` shows is
   equally unrelated).
2. Review `git diff` of the four files only. Stage them by explicit path
   (`git add musl/Containerfile Cargo.toml AGENTS.md docs/CONTRIBUTING.md`,
   never `-a`/`.`) and commit them as ONE commit with a plain-English title
   (for example "Move the musl build to Alpine 3.25.0 and the Rust floor to
   1.98.1"), body in plain English, trailer from the session attribution. The
   owner granted this commit (grant G); no push.
3. Confirm with `git show --stat HEAD` that the commit holds exactly those
   four files, and with `git status` that the unrelated edits (`monitor.rs`,
   `progress.rs`, anything else) are NOT included and are still modified in the
   working tree: leave them for their owner, do not stash, reset or commit them.
4. The new HEAD is the **base** every lane and the integration branch are cut
   from (re-record both tips). 02.1005 Task 2 then only verifies the committed
   edits (against `eix`, `podman run alpine:3.25.0`, `cargo metadata`, one
   grep) and fixes the #1006 text; it does not commit these four files.

## 2. Pre-flight owner questions (ask once, `AskUserQuestion`, then run)

A task blocked on an unanswered question is deferred to the end of its lane;
nothing else waits. Never take the default silently. After the owner decisions
of 2026-12-05 (§0) only these items stay open:

| # | Question | Blocks |
|---|---|---|
| G | Commit grant: DONE (the coordinator may commit, agents never). Nothing to ask. | none |
| Q9/989 | 989: the resume banner measures from the failure (default; owner may overrule) or from process start | 989 T3 (proceeds with the default) |
| Q10 | 989: a print-only change in `emerge_build/` is covered by the shared glibc+bash gate (default; owner may overrule) | none (shared gate) |
| Q12 | in-plan items asked at that moment: 880 T9 real build (go-ahead, disposable root), 877 T3 which imlate bugs to fix | those tasks |
| 993 S0 | `993 T0` finds how the agent detects a merge for the refused forced kill; if no reliable mechanism exists, STOP and ask the owner | 993 T1-T4 (and 995 T2/T4 which need 993 T1-T2) |

Everything else of the former table (Q1-Q8, Q11) is decided and lives in §0.

## 3. Agents and who runs what

At most **three agents alive at once**, counting implementers, reviewers,
`verify-pass`, `bed-runner`. Long scoped jobs through
`sh LLM/tools/scope/scoperun.sh` do not count as agents but do count for
CPU: never start two heavy jobs (gate, bed, musl build, probe) together.

| Role | Agent | Notes |
|---|---|---|
| Implementer | `general-purpose` (or `claude`) | one per task, own worktree, brief per `coordinator.md`; no commits, no subagents |
| Task reviewer | fresh `general-purpose`, told "read-only, do not edit", or the `code-review` skill on the diff | checks diff vs task, red rule, no adapted expectation |
| Fixtures (987 `p987*`) | `fixture-smith` | real md5-cache entry; verify the shape reproduces |
| Oracle captures (987 T1, 990 T1, 877, 880 S0, 968 probes) | `portage-oracle` / `probe-capture` | read-only evidence into `LLM/evidence/<plan>/` |
| Final gates | `verify-pass` (workspace + contract suite), `bed-runner` (L0/L1) | only in §6 |
| Close-out chores | `closeout-scribe` | serial, one plan at a time (shared backlog/what-this-proves) |
| Review of the whole diff, commits, merges (only the coordinator commits; agents never) | the coordinator, never delegated | |

## 4. Lanes (the dependency graph)

Rebuilt from the `## Execution facts` and `## Gaps left open` of the 13 plans.
Each lane has one sibling worktree at a time (`../portuale-<lane>`, branch
`backlog/<lane>-1205` cut from the base of Step 0b, `fixtures` symlink
recreated, `CARGO_BUILD_JOBS=8`, no shared `CARGO_TARGET_DIR`; about 26 GB of
`target/` per worktree). pmtest needs a same-named branch only for lane B (987,
989, 990); every other plan is portuale only (sestante tests live in
`crates/sestante/tests`, never in pmtest) and uses `PAIR_STANDALONE=<reason>`
or an empty same-name pmtest branch when `gate.sh` runs.

### Lane A: the agent chain (strictly serial, portuale only, not on the merge path)

`998 T1` -> `997 T1, T2` -> `997 T3, T4` -> `993 T0 (S0), T1, T2, T3` ->
`995 T1, T2, T3, T4` -> `1002 T1, T3`.

The last task of each plan (998 T1 Step 6, 997 T5, 993 T4, 995 T5, 1002 T4) is
a close-out and/or docs-plus-probe-recipe task: the implementer writes the
docs, example and probe recipe, the probes and DONE flips wait for §6.

Edges:

| Edge | Kind | Why |
|---|---|---|
| 998 T1 -> 997 T2 | hard | both edit `proto/src/validate.rs`; 998 makes `QCHECK_OPTIONS` `pub(crate)` and its pins must guard 997 T2 |
| 997 T1 -> 995 T3 | hard | `checked_eprefix` |
| 997 T4 -> 995 T3/T5 | soft | same files (`auth.rs`, `main.rs`, unit file, docs) |
| 997 T1 -> 997 T3 | hard | `main.rs` |
| 997 T1, T2, T3 -> 997 T4 | hard | T4 reuses them |
| 993 T0 -> 993 T1-T4 | hard | a STOP holds T1-T4 and 995 T2/T4 |
| 993 T1, T2 -> 995 T2, T4 | hard | `kill`, `write_input`, `resize`, proto `base64` |
| 993 T3 -> 995 T1 | hard | same `message.rs`, merged first |
| 995 T2, T3 -> 995 T4 | hard | `server.rs`, `ConnectionPeer` |
| 995 -> 1002 | soft | shared unit file and docs; 1002 changes no `.rs` file (Task 2 dropped), so the `serve_tls` peer-certificate helper is 995 T4's alone |
| 1005 T1 after 995 T3 / 997 T1, T3, T4 | soft | its musl smoke needles read `crates/portuale-agent/src/main.rs` text (`USAGE`, `no listening socket`): re-check them |

Same-file hot spots: `runner.rs`, `server.rs`, `auth.rs`, `main.rs`,
`message.rs`, `validate.rs`, the service unit, `docs/portuale-agent-network.md`.
Inside this lane no two tasks run together, except `997 T1 || 997 T2`
(disjoint files) when a spare agent slot exists. Each lane-A task runs only:
fmt, clippy on the two agent crates (plus `-p portuale-agent-proto`), those
crates' tests (2-6 min). No probe, no workspace suite, no `gate.sh` in this
lane until §6. No baseline gate exists yet: record the failing test names on
the base first (`doc_status_check.py` already reports violations on the base
tree; compare by name).

### Lane B: portuale core (987, 989, 990, 991; pmtest paired)

1. Parallel starters (evidence or new files, at most three agents with lanes A
   and C): `991 T1` (only `crates/sestante/tests/gemato.rs`; run it before
   968 T1 or merge by hand), `987 T1` (S0: fixtures `p987*` via
   `fixture-smith` plus the Portage capture), `990 T1` (3.0.83 capture, records
   decision (b), renames the contract test, adds the oneshot/depclean pins in
   `test_portuale.py`). pmtest has one writer at a time: `987 T1` first, then
   `990 T1`. A capture that contradicts the plan's premise is a STOP (§7).
2. `989 T1` (new `deterministic.rs`, new files only) and `989 T2` (conftest at
   import time; global, so serial with every other pmtest edit).
3. `987 T2` -> `987 T3` (code, then code notes; `failure.rs`, `scheduler.rs`,
   `source_merge.rs`, `buildpkgonly.rs`, `emerge_getbinpkg.rs`).
4. `989 T3` (pin rewrite across `test_portuale.py`, 83 pin lines in 3 files,
   corpus bless; **after** 987 T2 and after 990 T1 and 987 T1/T2 pmtest edits;
   the bless is the last pmtest change of the batch) -> `989 T4` (inventory
   sites, none known).
5. `990 T2` (code notes and docs, no code change; same
   `emerge_build/{failure,scheduler,source_merge}.md` notes as 987 T3, other
   hunks) after 987 T3. #990 is no longer on the merge path (decision (b)); the
   plan wins over any older note that says otherwise.
6. Close-outs of 987 T4, 989 T5, 990 T3, 991 T2 are deferred to §6.

Edges: 987 T1 -> 987 T2 -> 987 T3 (hard); 987 T2 -> 989 T3 (hard, `failure.rs`);
987 T3 -> 990 T2 (hard, same notes); 989 T1/T2 -> 989 T3 (hard); 987/990 pmtest
edits -> 989 T3 (soft, otherwise they rebase); 990 T1 -> 990 T2 (hard). 991 is
independent of 987/989/990.

### Lane C: sestante + musl (portuale only; disjoint crates and files)

Serial within a plan; plans interleave as agent slots allow. Each task: fmt,
clippy `-p sestante` and the task's own `--test`/`--lib` filter (1-3 min).

- `877 T1 -> T2`, then T3 asks the owner (Q12; waits on the owner, defer it to
  the end of the lane), then `T4` (new plan file and backlog entry; needs a
  fresh backlog number from the all-tier scan).
- `968 T1` (gemato; after 991 T1), `968 T2` first among the emirrordist tasks
  (every later emirrordist test needs `--mirror`), then `T3 -> T4 -> T5 -> T6
  -> T7` strictly in order (shared `tests/emirrordist.rs`; T4 and T5 both
  reshape `fetch.rs`; T7 writes a 512 MiB sparse file and needs
  `/usr/bin/time`). `968 T8` is the close-out, deferred to §6. T2 and T3 start
  with Portage captures that are not done yet.
- `880 T1` (S0: scratch `portuale ebuild` run of the crossdev distfile; a
  reproduced portuale bug is a STOP before T4) `-> T2 -> T3` (decided, not
  blocked) `-> T4 -> T5 -> T6 -> T7 -> T8`, strictly serial; `T4` also moves
  the `portuale` locator out of `eixsource.rs`. `T9` is owner-gated (real
  riscv64 build) and deferred to §6 and the owner's go-ahead.
- `1005 T1` early (builds `portuale-agent` only, NOT the `tls_client` example;
  runs on Alpine 3.25.0 from the start because Step 0b carries the base edit),
  `1005 T2` as a small verification/doc task, never together with T1 (same
  `Containerfile`). `1005 T3` is the tail (§6 step 4). The `ring` dependency
  added by 995 T4 is covered only by the agent package build in that gate.

Edges: 877 T1 -> T2 -> T3 -> T4; 968 T1 -> (independent of T2-T7); 968 T2 -> T3
-> ... -> T7 -> T8; 880 T1 -> ... -> T8 -> T9; 1005 T1, T2 -> T3. Across plans
only the shared files below bind lane C.

### File-overlap matrix to enforce

| Shared file | Plans | Rule |
|---|---|---|
| `crates/sestante/tests/gemato.rs` | 991 T1, 968 T1 | 991 first; else trivial add/add, keep both |
| `crates/sestante/tests/emirrordist.rs`, `emirrordist/fetch.rs` | 968 T2-T7 | one writer, in task order |
| `crates/sestante/src/eixsource.rs` and its note | 880 T4 | only 880 touches it |
| `emerge_build/{failure,scheduler,source_merge}.rs`, `emerge_getbinpkg.rs` | 987 T2, 989 T3 | serial, 987 first |
| `LLM/code-notes/portuale/emerge_build/{failure,scheduler,source_merge}.md` | 987 T3, 990 T2 | serial, different hunks |
| `pmtest/.../test_portuale.py` | 987 T1/T2, 990 T1, 989 T3 | one writer; 989 T3 last |
| `pmtest/.../conftest.py`, `corpus/*.json.xz` | 989 | serial with every pmtest edit; the bless is the last pmtest change |
| `crates/portuale-agent*/...`, `docs/portuale-agent-network.md`, service unit | lane A (998, 997, 993, 995, 1002) | lane A only; docs and unit-comment edits additive, merge by hand |
| `musl/smoke_test.sh` needles vs agent `main.rs` text | 1005 T1, 995 T3, 997 | re-check needles after those change `USAGE` |
| `Cargo.toml`, `musl/Containerfile`, `AGENTS.md`, `docs/CONTRIBUTING.md` | Step 0b, 1005 T1/T2 | committed once by Step 0b; 1005 T1/T2 never together |
| `LLM/backlog-tasks.md`, `LLM/what-this-proves.md` | all close-outs (877 writes no proof paragraph) | serial, §6 |
| `LLM/backlog-tasks-sestante.md`, `LLM/portage-quirks.md` (968 T5), `docs/sestante-scope.md` (880 only) | 877, 880, 968 close-outs | serial, §6 |

Wave-time rule: lane A, B, C each have exactly one implementer live; the
third-agent budget is split between reviewers and the next brief's
oracle/fixture helper. Review a lane's finished task while the other lanes keep
running.

## 5. Per-task loop (all lanes)

1. Brief at `.superpowers/sdd/batch-1205/<plan>-t<N>.md` (template in
   `coordinator.md`), with the task text **verbatim**, facts re-verified at the
   lane's current sha (line numbers in the plans are from 2026-12-05, base `f311e626`), the
   owner answers, the traps from §8, and only these commands:
   `cargo fmt --check`, `cargo clippy --release -p <crate> --all-targets`,
   `cargo test --release -p <crate> <one filter>` (cargo takes one positional
   filter: use `--test`/`--` forms the plan gives), and for pmtest tasks the
   **targeted** `pytest -k` only.
2. Dispatch the implementer in the lane worktree. No polling; wait for the
   notification.
3. Review: task reviewer + your own read of `git diff`. Red tests must be red
   by the plan's rule; pmtest red pins are `xfail(strict)` until the code
   commit. Two rejections of one task → STOP (§7).
4. Commit in the lane worktree yourself (pmtest first when paired, each
   quoting the other), title ≤ 72 chars, trailer from the session
   attribution. Log it in `.superpowers/sdd/batch-1205/log.md`.
5. After a lane task, cherry-pick onto the batch branch only at §6 (or when a
   later lane needs it: lane B's 989 T3 needs 987 T2; rebase the lane
   worktree on the lane's own earlier commits, never on other lanes).

## 6. The long-test tail (everything slow, once, at the end)

Per-task gates stay scoped; every workspace suite, contract suite, bed, probe,
musl build and merge gate that the plans' Execution facts assign to the final
tail runs here, once, on the integration branch `backlog/batch-1205` (cut from
the base of Step 0b in both repos; lanes cherry-picked in the order A, C, B so
the bless in 989 lands last; trivial add/add conflicts on the shared
append/flip files resolved by the coordinator). Only the coordinator commits;
agents never do.

Run strictly one heavy job at a time, cheapest first, each through
`scoperun.sh` with `check-work-space.sh` before and `ocstatus.sh` while
waiting:

| # | Step | Covers | Est. |
|---|---|---|---|
| 1 | `cargo fmt --check`, `cargo clippy --release --all-targets`, `cargo build --release`, `cargo test --release` (whole workspace; also `-p sestante` once more) | all plans (the agent plans' T-last, 998 Step 6, 997 T5, 1005 T3, 880/968 close-outs) | 10-15 min (a guess) |
| 2 | `python3 LLM/tools/doc_status_check.py` (against the base run, by name: it already reports violations on the base tree), `python3 LLM/tools/check_links.py LLM docs` (also not clean on the base: 91 broken links on 2026-12-05, compare by name), `code_notes_index.py` | docs of all plans | secs |
| 3 | `sh LLM/tools/gate.sh` once (includes the contract suite, about 15 min; corpus unchanged except 989's bless; `PAIR_STANDALONE=<reason>` or paired branches as in §4) | all | 45-90 min |
| 4 | musl: `bash musl/smoke_test.sh` on Alpine 3.25.0 (red probe at the 1005 T1 commit, then green, then a re-run on HEAD), floor check `cargo check --workspace --all-targets` with `rust-bin` 1.98.1 in a separate target dir (the host default `rustc` is 1.99.0 and never exercises the floor) | 1005 T3 | 3 builds of 5-15 min, plus 3-8 min |
| 5 | two-container probes: 993 (systemd container, incl. the kill-refused-in-merge case), 995 (attach, root shell, `dispatch-conf`, over the Unix socket and over mTLS), one at a time, evidence into `LLM/evidence/<plan>/probe.md`; 1002 has no probe (documentation only) | 993 T4, 995 T5 | 30-90 min each |
| 6 | glibc+bash test merge (`portuale-ebuild-merge`) **once** for the shared branch; evidence `LLM/evidence/merge-gate-backlog-987-resume-installed-copy.md` plus the 989 file if `pair_check.sh` wants one per branch | 987, 989 (not 990, 991) | about 38 min |
| 7 | L0 bed (`differential-test-bed/run/l0-resolver.sh`) via `bed-runner`, frozen binary profile (`PMTEST_PM=portuale-bed`) so cargo may rebuild; no L1 full bed | 987, 989 | about 6 min |
| 8 | sestante: 968's 512 MiB streaming test (`check_streams_a_large_file`, needs `/usr/bin/time`), the 200-file `-j1`/`-j8` check timing (seconds); `880 T9` real riscv64 build only with the owner's explicit go-ahead (`scoperun.sh`, budget 1 h, disposable root, never the live root) | 968, 880 | min / 1 h |

Plans without a merge-path file (990, 991, 877, 880, 968, 997, 998, 1002,
1005, 993, 995) need no glibc+bash gate and no bed. If a step fails: do not
adapt anything. Bisect by plan: re-run the failing step on the lane branches
(cut from the base plus that plan's commits), name the guilty plan, STOP that
plan (§7), and continue the tail for the others. Never rebuild `target/release`
while a bed run mounts it, except with the frozen-binary profile. Delete
finished `PMTEST_BASETEMP` dirs (about 11 GB each) between steps; never one a
live run uses.

After the tail is green: `closeout-scribe` one plan at a time (serial), each
with backlog `DONE <date>` plus hashes, `Status: done`, a `what-this-proves.md`
paragraph (877 writes none), and residues. Residue numbers are assigned at
close-out by scanning all tiers each time (`grep -nE '^[0-9]+\. \*\*'
LLM/backlog-tasks*.md` plus the staged `backlogs-todo.md`); until then plans
and notes carry the placeholder `#<RESIDUE-EVENTS>` (the 993 residue for
portuale structured events and view frames) and similar, never a guessed
number. Then run `doc_status_check.py` and `check_links.py` again. #990 closes
as "decided: parity, no behaviour change". Plans that STOPped or are
owner-gated stay OPEN with the STOP note.

## 7. STOP and owner-gated items

STOP exactly as `coordinator.md` §"STOP protocol" (`LLM/evidence/<plan>/STOP-<rule>.md`,
no stash/reset, move to an independent plan). Batch-specific STOPs:

- 987 or 990 S0: a Portage capture contradicts the plan's premise.
- 993 T0 finds no reliable way to detect a merge (write `STOP-merge-detection.md`, ask the owner).
- 995/993 security checklist item fails, or an unauthenticated peer reads a byte.
- 880 S0 reproduces a portuale bug (the plan says STOP); any 880 task that
  would write the live root runs only on the owner's go-ahead.
- 1005 T2: `eix` derivation gives a floor different from 1.98.1 at execution,
  or the 3.25.0 `rust` apk is not 1.100.x: report, do not guess.
- Any task needing a merge-path change outside 987/989.
- Two rejected reviews of one task.

Owner decisions stay with the owner: #998 widening (option A is decided: no
widening), the 993 S0 outcome if no merge-detection mechanism exists, 880 build
go-ahead, 877 T3.

## 8. Traps for this batch (add to every brief that touches them)

- Stale test binary: `cargo build --release` before `cargo test --release`
  whenever the workspace or pmtest runs.
- Fixtures need a real md5-cache entry (`fixture-smith`; `p987*`).
- `gate.sh` runs `git checkout -- fixtures/` and `git clean -fdq fixtures/`
  in `../pmtest`: never while a lane has uncommitted pmtest fixtures.
- 989's switch is in conftest at import time (about 150 tests copy
  `os.environ`); a `fixture_env()`-only change misses them.
- 993's forced kill must signal every process group of the session and
  record `Cancelled`/`"killed"` itself; a `killpg(leader)` kills only the wrapper.
- `cargo test` accepts one positional filter; several plans had broken
  commands, trust the plan text.
- `/usr/bin/imlate` crashes under Portage 3.0.83: the oracle is a patched
  scratch copy, never committed.
- Worktrees: no graft (use `grep -n`), `fixtures` symlink is untracked.
- `--ask` never prompts unless requested; plans touching prompts must not
  change that.
- No `#NNN` in code comments; history goes to `LLM/code-notes/…` and
  `code_notes_index.py` after adding a file.

## 9. Inconsistencies the final report must list (AGENTS.md rule)

From the plans' Execution facts: Containerfile comment floor 1.95 vs `Cargo.toml` 1.96.1
(fixed by the applied edits); #990's test name claims parity that holds in
fact (the plan's premise was inverted); ponte depends on the proto crate by
path, not git rev (ponte's `rust-version` left as is, owner decision);
`options.rs` is not where the agent's flags are parsed (`main.rs`); the repo
was on `backlog/978-observability-resolve`, not `backlog/982-983-events`.
Add whatever the tasks find.

Resolved by owner decision 2026-12-05 (no longer inconsistencies): Containerfile
`alpine:3.24.1` vs 3.24.4 elsewhere, AGENTS.md saying 3.25 is at rc2 (released
2026-12-03, Rust 1.100.1; #1006 text fixed to 1.100.x by 1005 T2), AGENTS.md's
`eix` example (it shows the real list now), and the backlog text "AGENTS.md
step 8" (the verification pass is step 8 of
`LLM/skills/portuale-next-slice/SKILL.md`, "Run the full verification pass",
now in the project skills; 880 keeps its own write-site review).

## 10. Final report

Per plan: DONE / STOPPED / owner-gated, lane branch, commit list in both
repos, tail results by test name, residues with their new numbers, owner
decisions not taken, §9 list. English in the repository; the owner reads
Italian, so write the chat report in Italian if asked.
