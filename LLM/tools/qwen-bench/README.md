# qwen-bench

Measures how well a local model (served by Strata) writes portuale code, so a
change to the harness around it can be kept or dropped on a number.

## What a task is

A commit of this repository that changes at most three source files and brings
tests in separate files. The model gets the parent tree plus those tests, the
commit message, and `opencode`. It passes when the tests that failed before the
commit now pass and none that passed breaks. Only its non-test sources are
graded, on a clean copy, so editing a test changes nothing.

The agent runs under `bwrap`: it sees the exported tree (no git history), the
toolchain, cargo's sources and `../pmtest/fixtures` read-only. It does have the
network, to reach Strata. Dependencies are fetched into the work directory, not
`~/.cargo`. Two things differ from a bare host: `shim/wget` drops
`--passive-ftp`, which wget2 rejects, and cargo is told to keep test executables
in `deps/`.

## Use

```sh
python3 bench.py mine              # candidates -> tasks.json
python3 bench.py validate          # keep those whose tests really flip
python3 bench.py check             # the real solutions must pass the grader
python3 bench.py run baseline      # one variant over every task
python3 bench.py rescore           # re-judge saved logs after a grader fix
python3 bench.py requality VARIANT # coverage and complexity of the passed tasks, niced
python3 bench.py report
```

Run the long ones through `LLM/tools/scope/scoperun.sh`. Results and logs go to
`~/.cache/portuale-bench` (`PORTUALE_BENCH_WORK` overrides). The model is
asked at `PORTUALE_BENCH_URL`, by default Strata's `http://127.0.0.1:8080/v1`.

Besides pass or fail, each task stores `clippy_warnings` and `fmt_diffs` (only
for the files the model touched, `null` if clippy or rustfmt is missing),
`model.diff` against `real.diff` (the commit's own change) with line counts, and
`seconds`. When `PORTUALE_BENCH_SERVER_LOG` names the llama-server log, it also
stores `gen_tokens_per_s` and `prompt_tokens_per_s` read from the lines the
server prints. `run --attempt N` keeps the N-th sample of a task apart.

`tasks-porting.json` is a second set: nine commits that ported Portage 3.0.84
changes, each told by the upstream-derived prompt in `porting-prompts/` (the
`porting-*` variants). Run it with `PORTUALE_BENCH_TASKS` (the task list),
`PORTUALE_BENCH_VALIDATED` (its expected tests) and `PORTUALE_BENCH_TARGET` (a
cargo target dir of its own) pointing at it, so it neither overwrites the first
set's files nor waits for a live run's cargo lock. Validate it the same way.

A variant is `variants/<name>.json`:

| Key | Meaning |
|---|---|
| `budget` | cap on reasoning tokens per request (Strata ignores `reasoning_effort`: high, medium and low gave the same length) |
| `instructions` | file, relative to this directory, that replaces `AGENTS.md` in the task tree |
| `context` | context size of the server, default 131072 |
| `repairs` | how many times to send back the failing test output |
| `hard` | `true`: commit title only and no tests in the tree; the model gets the signatures of new items the tests call |
| `message` | with `hard`, `true` gives the whole commit message instead of the title |
| `prompts` | with `hard`, a directory (relative to this one) whose `<task prompt>.md` replaces the commit title as the text of the task |

## Results

Qwen4 35B (UD-IQ4_XS) on an RX 7900 XTX, effort high, 30 minutes a task unless
the row says 2 h, one run of each. Totals are over 16 of the 18 tasks: two are
unfair and left out (see below).

| Variant | Server | Passed | What differs |
|---|---|---|---|
| `baseline` | Strata | 16/16 | tests in the tree, full commit message |
| `hard` | Strata | 6/16 | title only, tests hidden |
| `llama-base` | llama.cpp | 8/16 | `hard` on the other server |
| `llama-lora` | llama.cpp | 7/16 | `llama-base` with a LoRA trained on older commits |
| `inkling-base` | llama.cpp | 5/16 | Inkling-2-Mini, no LoRA |
| `swift-base` | llama.cpp | 8/16 | Swift-Qwen4-35B-A3B (IQ4_XS), no LoRA |
| `qwen4-lora2` | llama.cpp | 0/16 | `llama-base` with a LoRA trained on conversations rebuilt from diffs |
| `swift-lora` | llama.cpp | 0/16 | `swift-base` with a LoRA trained on 7 verified trajectories |
| `fable5-distill` | llama.cpp | 7/16 | Fable-5 distilled Qwen4 (Q6_K, PLE Q8_0, context 262144), 2 h timeout per task instead of 30 min. 15 built, 3 hit the 2 h limit, median 54 min. It solved none of the 7 tasks that `llama-base` and `swift-base` both failed, and 7 of the other 9 |
| `swift-ple` | llama.cpp | 9/16 | `swift-base` with Qwen4's PLE table at Q8_0 (`--ple`), KV cache `q8_0`, context 262144, 2 h per task. 16 built, 1 hit the 2 h limit, median 39 min. 25 clippy warnings and 4 fmt differences over the 16 builds. Passed `3a417a7d`, which no other model had, and `94b31724`; lost `404ca11f` against `swift-base` |
| `muse-glimmer` | llama.cpp | 9/16 | Muse Glimmer 1.5 30B (UD-Q5_K_M), context 262144, 2 h per task. 15 built, no timeout, median 24 min, about 34 tokens/s. 1 clippy warning and no fmt difference over the 15 builds |
| `llama-ple` | llama.cpp | 10/16 | `llama-base` with the PLE table at Q8_0 (from the Qwen4 UD-IQ4_XS file), context 262144, 2 h per task. 17 built, no timeout, median 40 min, about 66 tokens/s. 2 clippy warnings and no fmt difference over the 17 builds |
| `nemochonk` | Strata | 1/2 | NemoChonk-Nano-95B-A7B Compact on Strata (HIP, context 262144, thinking up to 12288 tokens), 2 h per task, only `25e4dc3b` and `fbb5b319`. Passed `fbb5b319` in 8 min; `25e4dc3b` built and failed one hidden test. About 67 tokens/s, no clippy warning or fmt difference on the two builds |

On nine tasks that `hard` built and failed:

| Variant | Passed | What differs |
|---|---|---|
| `hard-capped` | 2/9 | reasoning budget of 2048 tokens |
| `hard-brief` | 2/9 | `variants/brief.md` as `AGENTS.md` |
| `hard-early` | 4/9 | the same guide plus a rule to edit early (`variants/early.md`) |
| `hard-message` | 6/9 | `hard-early` with the whole commit message (2 to 11 lines of body) |

- The LoRA (one pass over 1402 edits from before every task) lowered perplexity
  on held-out commits from 3.07 to 2.05 and did not help on the tasks.
- The same weights gave 6/16 and 8/16 on the two servers, so the gain of
  `hard-early` is not beyond noise.
- `qwen4-lora2` never ran `cargo`: 15 of 18 tasks ended in 40 to 160 seconds
  with a broken build. The training conversations came from diffs and had no
  `cargo` runs.
- `swift-lora` used trajectories that `swift-base` itself produced on 12 older
  tasks (`variants/gen-swift.json`, `mine --until/--exclude`, `run --attempt`),
  kept only if the hidden tests passed and `cargo` had run. Seven rows (4
  copies each, 28 steps, sequences up to 147456 tokens) were too few: all 18
  tasks hit the 30 minute limit and 10 ended with a broken build.
- With the `swift-lora` adapter llama.cpp's Vulkan backend lost the device
  (`ErrorDeviceLost`, an `amdgpu` ring timeout) three times with the adapter in
  `q8_0` and once more in `f16`, at 78K to 101K tokens of context. The 18 task
  run in `f16` never went past 50K tokens, so the `0/16` was measured only
  below that. `swift-base` worked at 128K on the same server. The cause was not
  isolated, and a two hour retry of one task could not be completed.
- `swift-ple`, `llama-ple` and `muse-glimmer` have 4 to 5 times the time of the
  30 minute rows, a longer context and, for the first two, a better PLE table,
  so their gain over `swift-base` and `llama-base` cannot be put down to one
  of those changes. `llama-ple` is first with 10 of 16, one task ahead of
  `swift-ple` and `muse-glimmer`: within noise.
- Tokens per second: `llama-ple` about 66, `muse-glimmer` about 34, `swift-ple`
  about 33 on the five tasks whose speed was recorded (the first tasks ran
  before the speed parser was fixed). `swift-ple` also shared the CPU with the
  agent's builds.
- `a7394da5` is unfair and left out: its hidden tests need a changed signature
  of `entry_line`, and a `hard` prompt lists only new items. Only `baseline`,
  `swift-base` and one `llama-ple-t07` run passed it.
- `95481206` is unfair and left out: its tests need a `tempfile`
  dev-dependency that no prompt names, and with it the unchanged start tree
  passes all of them. The task measured only whether the model added that line.
- `6210083f`: eight models fail only one test that already existed
  (`an_adopted_kill_refuses_a_foreign_pid`); `inkling-base` fails another. The
  real solution passes the grader, twice, so the test is not flaky. The test
  waits for `last_event` to be exactly `reattached after an agent restart`. When
  the pid check fails the real code returns `None` and says nothing, while each
  of the eight models writes an explanation into `last_event`. In a `hard`
  variant the test file is not in the tree, so the model cannot see that
  constraint. The task measures whether existing status messages are left
  alone. A fairer variant would show the existing tests and hide only the new
  ones.

## Porting results

The nine tasks of `tasks-porting.json`, run as `porting-*` variants: `hard`, the
upstream-derived prompt, 2 hours a task, one run of each. Context is 262144,
except 131072 for `porting-swift-base`.

| Variant | Passed | Minutes, all tasks | Score, 9 tasks | Score, passed tasks | Concise / readable / fit, passed tasks |
|---|---|---|---|---|---|
| `porting-swift-base` | 9/9 | 240 | 17.4 | 17.4 | 3.1 / 3.3 / 3.4 |
| `porting-swift-ple` | 8/9 | 208 | 15.8 | 16.9 | 2.9 / 3.1 / 3.1 |
| `porting-nemochonk` | 8/9 | 210 | 15.3 | 16.5 | 2.6 / 3.1 / 3.0 |
| `porting-llama-ple` | 6/9 | 367 | 13.7 | 17.2 | 2.7 / 3.2 / 3.3 |
| `porting-muse-glimmer` | 6/9 | 149 | 12.9 | 15.5 | 2.7 / 3.0 / 2.5 |

`porting-nemochonk-ultra` ran one task only (`c6559238`): failed, score 6.

Six of these passes were first counted as broken builds: the patch changed a
signature and updated the old tests, and the grader dropped the model's test
files. They pass the whole suite with those files (see Limits). The three
failures on `3863c9fb` are one test that wants a blank line before a warning,
which the prompt does not ask for.

The score is a blind judgement of each patch against the real one, out of 20:
correctness (0 to 4, counted twice), conciseness, readability and fit with the
codebase (0 to 4 each). Conciseness is 0 for an incorrect patch, and a failed or
broken patch gets at most 1 for correctness, so the score on all nine tasks
mostly follows passed and failed.

- On the seven tasks passed by all of `porting-swift-base`, `porting-nemochonk`
  and `porting-swift-ple` they score 17.6, 16.7 and 16.7: about one point, no
  ranking on quality. `porting-muse-glimmer` is about 2 points behind the first
  on the tasks all four passed.
- `porting-nemochonk` writes somewhat heavier code. The extreme is `86e19c49`:
  about three times the lines of the real patch.
- The judge is a model (Claude), so this is a second opinion, not a
  measurement, and a difference of one point means nothing. It was not fully
  blind: the judge saw whether each patch passed and its added lines, and had
  seen the pass table by model before. Correctness and conciseness of the six
  patches above were judged again knowing which model wrote them.

## Council: three models on one task

`council.py` gives one task to the members of `council.json` (Swift base,
NemoChonk Compact, Muse Glimmer), one model on the GPU at a time:

1. each does the task alone;
2. each reads the other two patches and takes over what is better;
3. each scores the three patches, without names and in its own order, for
   concision, readability, style, cyclomatic complexity and consistency with
   Portuale, says whether each behaves as asked and whether it follows the
   instructions (two separate answers), and picks one to keep.

The winner is chosen by these keys, in order: it builds; at least half of the
other voters find it complete; two or three members want to keep it; the mean score
the other two gave it (out of 20, a member's own score does not count). A second
round that breaks the build is dropped for that member's first patch.

```
sh LLM/tools/scope/scoperun.sh council /var/tmp/council.log \
  python3 LLM/tools/qwen-bench/council.py run NAME --prompt task.md
```

`--task COMMIT --tasks FILE` takes a validated bench task instead; its hidden
tests are run after rounds 1 and 2 and shown only in the report, so it tells
whether the second round helps. Running the same `NAME` again goes on where it
stopped. Results are in `~/.cache/portuale-bench/council/NAME/`: `report.md`,
`winner.diff` (apply with `git apply`) and one directory per step.

A patch made elsewhere, by another agent or a person, can be judged with the
others. It does not vote and has no second round:

```
council.py add NAME WHO --tree DIR        # DIR is the start tree with the patch
council.py vote NAME BALLOT --with WHO    # report-BALLOT.md, winner-BALLOT.diff
```

Each of the nine steps can take up to 2 hours (`--timeout`), the votes 1
(`--vote-timeout`). The server scripts named in `council.json` are local to this
machine. With `thermal_guard` it caps the GPU memory clock above 98 C (needs
`sudo`, only inside the development container) and unloads the model at 104 C.
A model can recognise its own patch, so the own-score column shows the bias.

## Limits

- When the hidden tests do not build on a patch, they are tried again on the
  model's own test files with the commit's test changes added (`adapted_tests`
  in the result). A patch that changes a signature and updates the callers then
  passes. Read its test changes: a weakened assertion would pass too.
- Dev-dependencies that a commit adds for its tests are added to the graded
  tree, so `validate` now drops a task such as `95481206`.
- A test added inside a source file never reaches the model, so it is not
  required of it; a task with no other expected test is dropped.
- The commit message often says how the change was made, so scores are higher
  than for an open request. Compare variants with each other, not with 100%.
- Except in a `hard` variant the tests are visible: that measures implementing
  against tests, not design.
- A hard task can fail over an exact message or a detail only the test states.
  Read the diff before calling it a mistake.
- Two dozen tasks, one run each: a difference of one or two tasks is noise.
- Needs the model to be the only heavy user of Strata, or times are not
  comparable.
