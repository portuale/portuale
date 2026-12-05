# Coordinator skill — running Portuale's backlog plans in parallel

Status: living document, written 2026-12-05.
Read this before coordinating any multi-plan batch; it is addressed to the
next coordinator agent.

## When this applies

You are the **coordinator**: you hold one batch of plan files (usually
`LLM/0?.*.opus.md`), you dispatch implementers, you review every diff 
yourself, and you commit. The owner writes the plans and the decisions;
you do not invent scope.

The owner's standing rules win over this file:

- `portuale/AGENTS.md` and `docs/charter.md` are the contract. Portage is a
  teacher, not the oracle.
- Two repos, one project: `portuale` and `../pmtest`. Same branch name in
  both, opened together; **pmtest commits first**, each quoting the other.
- Commit and push only when asked. Merges into `main` are the owner's.
- Commit title ≤ 72 characters, real newlines in the body, trailer
  `Co-Authored-By: <actual model name> <noreply@opencode.ai>`.
- When the owner says "stop after X", stop after X. Do not fill the silence
  with extra backlog work.
- Owner-decision items stay OPEN. Never decide them for the owner.

## The shape of a batch

1. **Read the coordinator plan** (e.g. `LLM/02.001-999-coordinator.md`): the
   branch chain, the task loop, §7 STOP protocol, §8 gates, §9 report.
2. **Read every plan in the batch**, then the backlog entries they cover.
   Note the plans' own "would make this plan wrong" premises and STOP rules.
3. **Record the baseline** on the parent branch: the last gate's counts and
   the test names (not just the numbers) — a later gate is compared by name.
4. **Work one plan at a time**, but parallelise *tasks inside a plan* where
   the dependency graph and the files allow it (see "Waves").
5. **Close each plan** (backlog DONE, header `Status: done`, proof
   paragraph, residues) before starting the next, unless the next is a
   worktree-only evidence task that cannot conflict.

## Roles and the two reviews

- **Implementer**: a `general` subagent with a written brief. It edits and
  tests, never commits, never switches branches, never pushes, never spawns
  subagents. One implementer per task/worktree.
- **Reviewer**: a fresh read-only subagent (`muse-spark-ro` or
  `general` with "do not edit") gets the task text and `git diff`; it checks
  (a) the diff does what the task says and no more, (b) each red test was red
  by the plan's "What counts as red" rule, (c) no expected value was
  adapted, (d) conventions. Its findings feed you.
- **You** read the whole diff yourself. The coordinator's own review is
  never delegated. Then commit.

A finding goes back to the **same implementer session** (it has the context)
or a fresh one with the finding as the brief; re-review the new diff. Two
rejections of one task is a STOP.

## Briefs

Every task gets `.superpowers/sdd/<batch>/<plan>-t<N>.md`, containing:

1. A "Rules for every worker" block: do the work yourself; no subagents; no
   commit/branch/push; the exact repo and branch/worktree; no
   `ps`/`pgrep`/`pkill`; long jobs through `LLM/tools/scope/scoperun.sh`;
   report path and `Status: DONE|DONE_WITH_CONCERNS|BLOCKED`.
2. The task text **verbatim** from the plan, including its checkboxes.
3. The plan-level sections the task consumes: exact event/schema lines,
   owner questions with their answers, Global Constraints, the Review Focus
   lines that name this task, and the Interfaces of earlier tasks.
4. Facts verified against the current tree: function names, line numbers,
   the call sites, the structs, the helpers, and the traps (see below).
5. The commands to run, scoped (see "Verification").
6. What the report must contain.

Keep facts current: line numbers move. Say "verified at <sha>" and let the
implementer re-read.

### Plan-internal inconsistencies

Plans written in several passes contradict themselves. When an "exact"
block (a schema, an event line, a pinned literal) disagrees with an
"Interfaces" sketch, **the exact block wins** (it is what the consumer and
the tests pin), and you record the inconsistency in the batch log, the
close-out commit and the final report. Do not silently edit the plan; do not
let the implementer choose.

## Waves: parallelising without breaking the tree

You can parallelise safely in worktrees with the drawback that graft does 
not index worktrees and `fixtures` is a symlink.

- Put each worktree **as a sibling** of the main checkout:
  `/home/vivo/repo/PORTUALE/portuale-t<N>`. The tracked symlink
  `fixtures -> ../pmtest/fixtures` then resolves exactly as in the main tree.
- `fixtures` is **gitignored and untracked**: a fresh worktree has no
  `fixtures` entry. Create it:
  `ln -sfn ../pmtest/fixtures /home/vivo/repo/PORTUALE/portuale-t<N>/fixtures`.
- Each worktree gets its own branch cut from the current tip:
  `git worktree add -b backlog/<plan>-t<N> ../portuale-t<N> <sha>`.
- `graft` is unavailable there: tell the implementer to use `grep -n`/read.
- Each worktree has its own `target/` (≈26 GB). Check `df -h /home`: three
  or four fit; clean the worktrees after the merge.
- Builds are CPU-heavy. Tell each agent `CARGO_BUILD_JOBS=8` so four agents
  do not oversubscribe 32 threads.
- **No shared `CARGO_TARGET_DIR`**: cargo serialises on the lock and thrashes
  fingerprints between trees.

### What may run in parallel

Only tasks whose **files are disjoint**. Check the plan's file lists:

- Different crates (e.g. `sestante` vs `portuale`) → safe.
- Same crate, different files, but no shared module → safe in separate
  worktrees.
- All tasks that append a function to the **same** `events.rs` → they will
  conflict at the same insertion point. Either (a) accept trivial add/add
  conflicts and resolve them yourself at merge time (cheap, additive), or
  (b) make one task own the whole module (all emitters) and let the rest add
  only call sites. Do not let two agents in one worktree.
- Evidence-only tasks (S0 probes, captures) have no product code and can run
  in parallel with anything; commit the evidence on its own branch and merge
  it when the plan's branch opens.

### Merge strategy

Keep the main branch linear:

```
cd /home/vivo/repo/PORTUALE/portuale
git cherry-pick <worktree-commit>      # preferred
```

or `git merge --no-ff` if the owner wants the parallel history. Never merge
while the main checkout has an implementer's uncommitted edits: cherry-pick
after that task's commit, or wait.

Commit in the worktree first (you, not the agent), then cherry-pick. Record
the final main-branch hash in the batch log; the worktree hash is not the
one the backlog will cite.

## The task loop, concretely

1. Write the brief.
2. Dispatch `subagent` (`agent: general`), paste the brief path and repeat
   the hard constraints in the prompt. Never sleep/poll; the harness
   notifies you. Do not start a second copy.
3. While it runs, prepare the next briefs or review earlier diffs. Do not
   build heavy things on the same machine if a cost measurement is running.
4. On the report: read the diff (`git diff`, `git diff --stat`), run the
   targeted tests yourself if cheap, then commit.
5. Record in `.superpowers/sdd/<batch>/log.md`: task, agent, finding,
   commits (both repos), gate result.

## Verification policy (defer the long tests)

The full suite is minutes and the contract suite ~15 minutes. Do not run
them per task; the owner accepted this policy:

- **Per task**: the task's own unit/integration tests, the touched crate's
  tests, `cargo fmt --check`, `cargo clippy --release -p <crate>
  --all-targets`.
- **Per plan**: the whole workspace suite once (`cargo test --release`).
- **At the end of the batch/plan**: `sh LLM/tools/gate.sh` through
  `scoperun.sh` (workspace + contract suite), and any bed the plan requires.
- Resolver/merge-path changes still need their special gates: the L0 bed
  after resolver changes (unless the plan proves the bed never exercises the
  changed path), glibc+bash test merge after merge-path changes.
- Cost gates (resolver hot path): `perf stat -e instructions:u`, median of
  10 after one warm-up, ≤ 1% instructions with and without the variable;
  `hyperfine` wall reported. A wall slowdown larger than the baseline's
  spread is a STOP (the owner may accept it after seeing the numbers — ask,
  do not tune blindly).

### Long jobs

```
sh LLM/tools/scope/scoperun.sh <slug> <log> <cmd...>
sh LLM/tools/scope/ocstatus.sh <slug> <log> [hung_secs]
sh LLM/tools/scope/scopewait.sh <slug> [secs]
sh LLM/tools/scope/ocstop.sh <slug>
sh LLM/tools/check-work-space.sh
```

Never `ps`, `pgrep -f`, `pkill -f` to decide whether a job runs or to kill
it. A full suite leaves ~11 GB in `PMTEST_BASETEMP`; delete only finished
scratch dirs `sudo rm -rf /var/tmp/<your_files>` is permitted.

## The STOP protocol

A plan's STOP rule firing (wall cost, premise wrong, red test not red by the
rule, a gate failure the task did not cause, a needed owner decision) means:

1. Stop that plan; do not adapt a fixture, pin or expected value to get past.
2. Write `LLM/evidence/<plan>/STOP-<rule>.md`: rule, command, expected,
   actual verbatim, what had changed, what is blocked.
3. Leave the working tree as it is: no `stash`, no `reset`; commit nothing
   of the stopped task.
4. Move to the next plan only if it does not depend on the stopped one.
5. Report to the owner with the numbers and the decision needed.

If the owner then decides to accept the cost/risk, annotate the STOP file
with the resolution and continue from the uncommitted tree.

## Commits

- pmtest first, then portuale, quoting the pmtest short sha in the portuale
  title: `Do the thing (#123, pmtest abc1234)`.
- Title ≤ 72 chars. Body: what changed, why, the exact evidence (counts,
  shas, file lists, `ok` rules, the caller table the task demanded), the
  gate result, residues. No backlog numbers in **code** comments; commit
  messages and `LLM/` notes may carry them.
- Standalone portuale commits say "pmtest untouched" when true.
- After a cherry-pick, the hash changes: update the log and cite the final
  hash in the close-out.

## Close-out of a plan

- Backlog entry: replace `OPEN` with `DONE <date>` and the branch + hashes +
  tests + residues; keep the original text below (the house style).
- Plan header: `Status: done (...)` with the same hashes.
- `LLM/what-this-proves.md`: one paragraph — what a user can now do, what
  was proven and how (tests, bed, probe), residues.
- Residues: scan **every** `LLM/backlog-tasks*.md` for the next free number
  (`grep -nE '^[0-9]+\. \*\*'`), never reuse. Tier 3 for small gaps, with a
  premise and an oracle.
- `python3 LLM/tools/doc_status_check.py` (compare with the baseline count;
  no new violation naming the plan) and
  `python3 LLM/tools/check_links.py LLM docs`.
- Code notes: `LLM/code-notes/<crate>/<path>.md` for history/why; no backlog
  numbers in code comments. Run `LLM/tools/code_notes_index.py` after adding
  a notes file.
- Pair-check warnings about old unsuffixed commits are expected on a long
  branch; do not "fix" them.

## Traps that cost time (learn from these)

- **Stale test binary**: the tests run `target/release/portuale` and panic
  at `self_exe.rs` if it is missing or older than the sources. `cargo build
  --release` before `cargo test --release` when in doubt; a test failure
  that only appears under the suite is often this.
- **External writes revert uncommitted work.** Something outside the agent
  (an editor, a sync, another agent) has twice reverted uncommitted files in
  this project. Commit promptly after review; do not leave a reviewed tree
  uncommitted for hours.
- **The cost-gate wall noise.** Sequential `hyperfine` blocks drift. Use an
  interleaved control with rotated order; balance positions (a naive
  `ORDERS[round % 3]` puts one config at one position 6/9 times). Report
  medians, σ, min–max, paired wins, and the instruction count; let the owner
  decide when the rule fires.
- **Event pairing**: a `pkg_done` without a `pkg_start` (e.g. `--fetchonly`)
  is a contract break even if the plan names the `done` site. Give the
  loop a silent mode that keeps observability counters and suppresses the
  events.
- **`serde_json` is not a runtime dependency of `portage-util`** (no
  `[workspace.dependencies]` table in this workspace); add it as a
  `[dev-dependencies]` entry only.
- **Fixtures**: a hand-written ebuild needs a real md5-cache entry; build it
  with `muse-fixture-smith` or verify with `egencache` byte-identical and
  `scripts/md5_cache_audit.py`. ebuild comments carrying item numbers are
  normal in pmtest (neighbours do it).
- **pmtest test helpers**: reuse `_run_with_event_fd`/`_progress_lines` and
  the existing fixture roots; do not create a second fixture for the same
  shape.
- **`--ask` without a TTY**: portuale reads stdin; check the existing prompt
  tests before assuming a PTY is needed.
- **`--json` may return before a display hook** (e.g. the `plan` event site).
  That is a mode limitation to document or file, not a reason to move the
  hook into a path that would double-emit.
- **Backlog numbers** are global across tiers: scan all files before filing.
- **Owner-decision entries** (#990 world-on-postinst, #998 allowlist
  widening, ...) stay OPEN; report them, do not "fix" them.

## Templates

### Brief skeleton

```markdown
# <plan> Task <N> brief — <title>

## Rules for every worker (read first)
- Do the work yourself; no sub-agents.
- Repo/branch/worktree: ...; do NOT commit, switch branches, push.
- Read AGENTS.md and plan <file>: <sections>.
- No ps/pgrep/pkill; long jobs through LLM/tools/scope/scoperun.sh.
- Report to .superpowers/sdd/<batch>/<plan>-t<N>-report.md ending
  Status: DONE | DONE_WITH_CONCERNS | BLOCKED.

## Task <N> (verbatim)
<the plan's task text>

## Exact lines / schema
<the exact block the consumer pins>

## Facts verified at <sha>
- file:line, function, call site, helper, struct...

## Traps
- ...

## Commands
cargo fmt --check
cargo clippy --release -p <crate> --all-targets
cargo test --release -p <crate> <filter>

## Report
<what the report must contain>
```

### Dispatch prompt skeleton

```
You are the implementer for Task <N> (<title>) of plan <file>.
Work read/write in <worktree>; branch <branch>, cut from <sha>.
Read the full brief first: <path>. Follow it exactly.
Hard constraints repeated: no sub-agents; no commit/branch/push; no
ps/pgrep/pkill; long jobs through scoperun.sh; <CARGO_BUILD_JOBS=8>;
do not run the whole workspace suite or pmtest.
Deliver: <files>. Report at <path> ending Status: ...
Return only status, files, a one-line test summary and concerns.
```

### Log entry skeleton

```
- **<plan> Task <N> DONE, commit `<sha>`** "<title>". <one-line what>.
  <tests/gate>. <concerns/residues>.
```

## Wave checklist

- [ ] Dependency graph drawn (which task consumes which interface).
- [ ] File-overlap matrix checked; no two agents in one tree.
- [ ] Worktrees are siblings; `fixtures` symlink created; branches cut.
- [ ] Briefs written with facts verified at the current sha.
- [ ] Each prompt repeats the hard constraints and the scoped commands.
- [ ] Long tests deferred to the plan gate; cost/bed gates identified.
- [ ] Main tree clean before cherry-picks; final hashes recorded.
- [ ] Worktrees removed after the merge (`git worktree remove <dir>`), target
      dirs deleted, disk checked.
- [ ] Owner told what is running and what is next; stop when told.

## Worked example (the 02.976-984 batch, 2026-12-04/05)

- Branch chain, one plan at a time, same branch name in both repos; #984,
  #980, #981, #976, #979 closed with paired commits and one full gate each.
- #979's last task (the two-container TLS probe) ran while the close-out gate
  was being prepared; the probe evidence and the close commit were separate.
- #982-983 Task 1 (pubgrub counters) hit the plan's wall STOP: instructions
  passed 30x, the interleaved wall control showed +0.9%/+1.8%. The
  coordinator wrote `LLM/evidence/02.982/STOP-wall.md`, left the tree
  uncommitted, and asked the owner with three options. The owner accepted;
  the STOP file got a "Resolution" section and the task was committed.
- Task 2 (formatter/writer) ran alone in the main tree.
- Wave 1: Task 3 in the main tree, Task 8 (sestante) in
  `../portuale-t8`, and #978's S0 probe in `../portuale-s0`, all cut from
  the Task 2 commit. S0 and Task 8 were committed on their own branches;
  Task 8 was cherry-picked after Task 3 committed.
- Wave 2: Tasks 4, 5, 6, 7 in `../portuale-t4` … `-t7`, cut from the Task 3
  commit. All four append to `events.rs`; add/add conflicts were expected
  and resolved by concatenation at cherry-pick time.
- Task 9 (contract tests + fixture `p983elog` + one `gate.sh` + close-out)
  ran in the main tree after the four cherry-picks.
- The `p983elog` fixture was built by `muse-fixture-smith` during Wave 1,
  uncommitted, and entered Task 9's pmtest commit.
- Long suites were deferred: per task only the touched crate's tests, fmt
  and clippy; the workspace suite once per plan; the contract suite and the
  gate at the close-out.

## Final report to the owner

Per plan: DONE/STOPPED, branch, commit list (both repos), gate result by
test name, residues. Then the open items and the owner decisions you did
not take. The owner reads Italian; the repository docs and commits are
English.
