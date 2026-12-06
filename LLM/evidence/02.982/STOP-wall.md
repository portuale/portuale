# STOP — #982 Task 1, wall-time rule

Written 2026-12-05 by the coordinator (`LLM/02.976-984-coordinator.md` §7).
Branch `backlog/982-983-events`; the Task 1 change is in the working tree,
uncommitted. Nothing from the stopped task was committed; nothing was
stashed or reset.

## Rule

`LLM/02.982-983-structured-events.opus.md`, "Global Constraints" (the same
rule as `02.977`, "Cost criterion"):

> Cost gate for #982 only (resolver hot path): `perf stat -e instructions:u`,
> median of 10 runs after one warm-up, `emerge -puDN @world
> --solver=pubgrub` on the host, at most 1% above the baseline, with and
> without the variable; `hyperfine` wall time reported, a slowdown larger
> than its spread is a STOP (rule of `02.977`).

`02.977` states the reason: "A wall-time slowdown larger than the spread is
a STOP even if instructions pass (contended atomics cost cycles, not
instructions)."

## Command

```
sh /tmp/opencode/982/measure.sh          # warm-up, perf x10 + hyperfine x10 per build
python3 /tmp/opencode/982/interleaved.py # 9 rounds, rotated order, wall only
```

Both under `scoperun.sh` (`p982-cost`, `p982-wall`); nothing else built or
tested while they ran. Raw data `/tmp/opencode/982/`.

## Expected

Instructions median ≤ 1% above the baseline in both configurations, and a
wall delta not larger than the baseline's spread.

## Actual (verbatim from `LLM/evidence/02.982/cost.md`)

Instructions — **PASS**:

| build | median | delta |
|---|---|---|
| `base` | 667.922 G | — |
| `final-nofd` | 668.150 G | +0.034% |
| `final-fd` | 668.036 G | +0.017% |

Wall, sequential `hyperfine -i --warmup 1 --runs 10`:

| build | wall median | wall σ | min … max |
|---|---|---|---|
| `base` | 33.981 s | 0.057 s | 33.904 … 34.067 s |
| `final-nofd` | 34.310 s | 0.152 s | 34.041 … 34.513 s |
| `final-fd` | 34.193 s | 0.108 s | 34.060 … 34.376 s |

Wall, interleaved control (9 rounds, rotated order, no `perf`):

| build | wall median | wall mean | σ | min … max |
|---|---|---|---|---|
| `base` | 34.037 s | 34.093 s | 0.225 s | 33.759 … 34.573 s |
| `final-nofd` | 34.253 s | 34.398 s | 0.292 s | 34.154 … 35.074 s |
| `final-fd` | 34.491 s | 34.699 s | 0.614 s | 34.307 … 36.244 s |

Paired against `base` within each round: `final-nofd` +0.305 s mean,
8 of 9 positive; `final-fd` +0.606 s mean, 9 of 9 positive. Median deltas
+0.216 s (+0.63%) and +0.454 s (+1.33%).

The baseline σ is 0.225 s; both deltas are larger. The baseline min–max
spread is 0.814 s; both deltas are inside it. The `02.977` evidence judged
its own 17–45 ms delta against the baseline σ (49 ms) and called it "inside
the baseline's own σ and spread"; by that reading this one is not inside.

The interleaved rotation is also not balanced per position: `fd` ran third
in 6 of 9 rounds and `nofd` second in 6 of 9, while the pooled third position
is 0.16 s slower than the second. A two-way (config + position) estimate
gives `nofd` +0.36 s (+1.05%) and `fd` +0.55 s (+1.6%) against `base` — the
conclusion does not change.

## What had changed

`crates/portage-repo/src/solver_bridge.rs`: `BridgeRepo.progress` (an
`Option<Arc<ProgressCounters>>`), one `bump_nodes` per `versions_for` call,
one `bump_deps` per dependency entry of each returned row, three
`set_phase` stores, four test constructions with `progress: None`, and the
unit test `pubgrub_bumps_nodes_and_deps`. 66 added lines, no new dependency,
no change to the default solver.

With `PORTUALE_EVENT_FD` absent, `progress` is `None`: the added work is a
few predictable branches per resolve phase and one 8-byte struct field. With
it, the resolver bumps relaxed atomics and the 10 fps timer reads the same
`ProgressCounters` (no other thread touches them). The instruction count
does not see a cost; the wall control does, and the plan does not allow
trading that away silently.

## Why this is a stop and not a tuning task

The rule says a wall slowdown larger than the spread is a STOP "even if
instructions pass", and explicitly forbids blind tuning. The only
attribution hypothesis left (code layout, the timer's 10 Hz read of the
counter cache line) cannot be tested without changing the hot path or the
binary layout, which is exactly what the rule says not to do unilaterally.

## Decision needed

Whether to accept the ~1–1.6% wall cost on `--solver=pubgrub` with
instructions passing by 30x, or to stop #982 and investigate the attribution
before shipping. Until that decision, #982 Task 1 is not committed and
#982-983 Tasks 2–9 (and #978, which builds on this branch) are on hold.

## Resolution

**Owner decision 2026-12-05: accept and commit.** The instruction gate — the
measurable one — passes by 30x; the wall delta is inside the baseline's
min–max range; the contended-atomics mechanism the rule guards against does
not apply (the resolver is single-threaded, the timer only reads at 10 Hz);
and the no-fd build shows the same ~0.3 s without any counter bump, so that
part is binary layout, not the counters. The task was committed as verified
and the plan continued.

