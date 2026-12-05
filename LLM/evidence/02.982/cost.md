# 02.982 Task 1 — pubgrub progress counters: cost and L0 decision

Task: `--solver=pubgrub` leaves `nodes`/`deps` at 0 in the `progress` event
(backlog #982, residue of #977 S2). Plan
`LLM/02.982-983-structured-events.opus.md`, Task 1. Branch
`backlog/982-983-events`; the coordinator commits.

## Step 0 — does the L0 bed exercise pubgrub?

**No. The L0 bed is skipped for this change.**

Evidence (pmtest, same branch):

- `differential-test-bed/run/l0-resolver.sh` passes the operator knob with an
  empty default: `-e "L0_PORTUALE_OPTS=${L0_PORTUALE_OPTS:-}"`. The script
  itself never contains `--solver`, and no other line sets the knob.
- `differential-test-bed/layers/l0/in-container.sh:17` documents the knob as
  the opt-in for another solver: `L0_PORTUALE_OPTS="" extra flags for
  portuale's argv only (e.g. `--solver=pubgrub` for the #34 pubgrub ...)`.
- `differential-test-bed/run/l0-health.sh:11` is the only runner that names
  `--solver=pubgrub` in a comment, and it is not `l0-resolver.sh`.

So a default `l0-resolver.sh` run resolves every atom with the default
backtracking solver. It cannot execute the code this task changed (the
pubgrub bridge), and a green or red bed would say nothing about it. The
plan's exception (`02.982-983...`, Global Constraints) applies: record the
skip here instead of running it. The default solver's paths are unchanged by
this task.

Run with the frozen binary would be needed only to check regression of the
untouched default solver; the workspace tests and the contract suite cover
that, and the L0 bed on the host takes a container build.

## Method

- Host: AMD Ryzen 9 5950X, 32 threads, Linux 6.18.65-serv, rustc/cargo
  (see `Portuale` toolchain), ~2,180 installed packages.
- Command: `portuale emerge -puDN --solver=pubgrub @world`, stdout/stderr to
  `/dev/null`; exit 1 from the host tree's existing slot conflict, identical
  in every configuration (so `hyperfine -i`).
- Baseline: the pre-change tree. `git archive HEAD` (HEAD `ace61536`, before
  this task's uncommitted change) built in
  `/tmp/opencode/982/base-target/release/portuale` (sha256
  `7c6c6534a65360d22bf388f4085a6a3c30e8dede640b19eb98613797f1169731`); the
  final binary is `81af2a5d6c6a4fca231a2c12de2ae53d5cc5a4619788fbd170d7fc0370e41069`.
- Final: this tree's `target/release/portuale`; a later content-free rebuild
  reproduced the same sha256, so the binary below is the current source's.
- Configurations:
  - `base` — pre-change binary, no variable.
  - `final-nofd` — this tree, no variable.
  - `final-fd` — this tree, `PORTUALE_EVENT_FD=3` with fd 3 on `/dev/null`.
- Protocol: one untimed warm-up, then `perf stat -e instructions:u` × 10 and
  `hyperfine -i --warmup 1 --runs 10` × 10, sequentially; nothing else was
  built or tested while a measurement ran.
- Raw data: `/tmp/opencode/982/{base,final-nofd,final-fd}/` (`instructions.csv`,
  `perf-*.csv`, `hyperfine.json`).

## Results

### `perf stat -e instructions:u` (user-space instructions, 10 runs each)

| build | median | mean | min … max |
|---|---|---|---|
| `base` | 667.922 G | 667.827 G | 667.347 … 668.284 G |
| `final-nofd` | 668.150 G | 668.019 G | 667.516 … 668.352 G |
| `final-fd` | 668.036 G | 668.036 G | 667.658 … 668.439 G |

Deltas against the baseline median:

| build | instructions delta | worst run vs best baseline run |
|---|---|---|
| `final-nofd` | **+0.034%** | +0.151% |
| `final-fd` | **+0.017%** | +0.164% |

Both are more than an order of magnitude inside the 1% gate; the worst single
run of either build (+0.164%) is smaller than the baseline's own spread
(668.284 / 667.347 = +0.14%).

### `hyperfine` wall time (10 runs each, `-i`)

| build | wall median | wall σ | min … max |
|---|---|---|---|
| `base` | 33.981 s | 0.057 s | 33.904 … 34.067 s |
| `final-nofd` | 34.310 s | 0.152 s | 34.041 … 34.513 s |
| `final-fd` | 34.193 s | 0.108 s | 34.060 … 34.376 s |

The three configurations ran as contiguous blocks (`base`, then `final-nofd`,
then `final-fd`). The wall medians are non-monotonic: the build with the
counters running (`final-fd`) is faster than the one without them
(`final-nofd`), which the code cannot explain. The block-order drift is larger
than the instruction cost, so an interleaved control was run before judging
the wall STOP rule.

### Interleaved wall control

Nine rounds, each running all three configurations in a rotated order, wall
measured with `time.monotonic()`, stdout/stderr to `/dev/null`, no `perf`
(`/tmp/opencode/982/interleaved.json`):

| build | wall median | wall mean | σ | min … max |
|---|---|---|---|---|
| `base` | 34.037 s | 34.093 s | 0.225 s | 33.759 … 34.573 s |
| `final-nofd` | 34.253 s | 34.398 s | 0.292 s | 34.154 … 35.074 s |
| `final-fd` | 34.491 s | 34.699 s | 0.614 s | 34.307 … 36.244 s |

Paired against `base` within each round: `final-nofd` +0.305 s mean (8/9
positive), `final-fd` +0.606 s mean (9/9 positive). The isolation of the
interleaved data does not remove the gap, so the sequential "no slowdown"
reading is not supported: there is a small, repeatable wall cost of about
0.6-1.8% that is not visible in the instruction count.

## Verdict

Instructions: **PASS** in both configurations (+0.034% without the variable,
+0.017% with it; worst single run +0.164%). The `Option` branch and the
`Relaxed` bumps add nothing measurable to the instruction count.

Wall: **concern, reported not tuned.** The interleaved control shows
`final-nofd` about +0.3 s (+0.9%) and `final-fd` about +0.6 s (+1.8%) on a
34 s resolve, without a matching instruction increase; the code change is a
handful of branches and atomics, so code layout and the per-entry atomic
bumps are the only plausible sources. This is around the plan's STOP line
("a slowdown larger than its spread"): +0.6 s is larger than the baseline's
0.225 s σ, and `final-fd` is slower than `base` in 9 of 9 interleaved rounds.
The worker did not tune the hot path (no layout experiments, no counter
thinning); the coordinator/owner should decide whether a ~1-2% wall cost on
`--solver=pubgrub` is acceptable while the instruction gate passes by 30x.


