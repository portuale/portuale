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
python3 bench.py report
```

Run the long ones through `LLM/tools/scope/scoperun.sh`. Results and logs go to
`~/.cache/portuale-bench` (`PORTUALE_BENCH_WORK` overrides). The model is
asked at `PORTUALE_BENCH_URL`, by default Strata's `http://127.0.0.1:8080/v1`.

A variant is `variants/<name>.json`:

| Key | Meaning |
|---|---|
| `budget` | cap on reasoning tokens per request (Strata ignores `reasoning_effort`: high, medium and low gave the same length) |
| `instructions` | file, relative to this directory, that replaces `AGENTS.md` in the task tree |
| `context` | context size of the server, default 131072 |
| `repairs` | how many times to send back the failing test output |
| `hard` | `true`: commit title only and no tests in the tree; the model gets the signatures of new items the tests call |
| `message` | with `hard`, `true` gives the whole commit message instead of the title |

## Results

Qwen4 35B (UD-IQ4_XS) on an RX 7900 XTX, effort high, 30 minutes a task, one run
of each.

| Variant | Server | Passed | What differs |
|---|---|---|---|
| `baseline` | Strata | 17/18 | tests in the tree, full commit message |
| `hard` | Strata | 6/18 | title only, tests hidden |
| `llama-base` | llama.cpp | 8/18 | `hard` on the other server |
| `llama-lora` | llama.cpp | 7/18 | `llama-base` with a LoRA trained on older commits |
| `inkling-base` | llama.cpp | 5/18 | Inkling-2-Mini, no LoRA |
| `swift-base` | llama.cpp | 9/18 | Swift-Qwen4-35B-A3B (IQ4_XS), no LoRA |
| `qwen4-lora2` | llama.cpp | 0/18 | `llama-base` with a LoRA trained on conversations rebuilt from diffs |
| `swift-lora` | llama.cpp | 0/18 | `swift-base` with a LoRA trained on 7 verified trajectories |
| `fable5-distill` | llama.cpp | 7/18 | Fable-5 distilled Qwen4 (Q6_K, PLE Q8_0, context 262144), 2 h timeout per task instead of 30 min. 14 built, 3 hit the 2 h limit, median 54 min. It solved none of the 8 tasks that `llama-base` and `swift-base` both failed, and 7 of the other 10 |

On nine tasks that `hard` built and failed:

| Variant | Passed | What differs |
|---|---|---|
| `hard-capped` | 2/9 | reasoning budget of 2048 tokens |
| `hard-brief` | 2/9 | `variants/brief.md` as `AGENTS.md` |
| `hard-early` | 4/9 | the same guide plus a rule to edit early (`variants/early.md`) |
| `hard-message` | 6/9 | `hard-early` with the whole commit message (2 to 11 lines of body) |

- The LoRA (one pass over 1402 edits from before every task) lowered perplexity
  on held-out commits from 3.07 to 2.05 and did not help on the tasks.
- The same weights gave 6/18 and 8/18 on the two servers, so the gain of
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
  run in `f16` never went past 50K tokens, so the `0/18` was measured only
  below that. `swift-base` worked at 128K on the same server. The cause was not
  isolated, and a two hour retry of one task could not be completed.

## Limits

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
