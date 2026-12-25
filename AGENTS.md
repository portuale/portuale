# AGENTS.md

When the documentation and the existing code disagree, follow the conventions
used in the code, and in your final reply point out each inconsistency you found.

Entrypoint for LLM/agent work on this repo. **Read
[`docs/charter.md`](docs/charter.md) first**: portuale is an independent Gentoo
package manager aiming at a healthy installation. Portage is a teacher, not the
oracle and not the goal. The charter wins over any older passage that says
"mimic Portage", "drop-in replacement" or "Portage is the oracle". Then read
[`LLM/agent-context.md`](LLM/agent-context.md): settled goals, hard
constraints, architecture decisions, current state, open backlog.

Durable how-to knowledge is in [`LLM/skills/`](LLM/skills/), one skill per kind
of work, loaded on demand:

| Work | Skill |
|---|---|
| "next slice", scoping, tests, docs, commit format | `portuale-next-slice` |
| S0, planning, gates, close-out, two-repo pairing, backlog numbers | `portuale-slice-delivery` |
| fixtures, CASES, pins, corpus, L0/L1 beds | `portuale-tests-harness` |
| fixture md5-cache, polluted fixtures, vacuous tests, corpus bless, Portage option mismatches | `portuale-fixtures-and-captures` |
| reading a /Portuale run, fs-test, fs-check | `portuale-fs-test-runs` |
| delegating to agents, long jobs, liveness, stuck workers | `portuale-agents-and-jobs` |
| mirror, `/tmp` `/var/tmp` space, sudo, missing programs | `portuale-host-environment` |
| what is correct; Portage probes and captures | `portuale-oracle-probing` |
| health checks for the charter's properties | `portuale-health-checks` |
| resolver | `portuale-resolver` |
| ebuild phases, merge, VDB, glibc+bash gate | `portuale-ebuild-merge` |
| printed output | `portuale-output-contract` |
| Rust style, comments, code notes | `portuale-code-conventions` |
| Portage source locations | `portage-source-map` |
| backlog items filed as "portage-atlas comparison", side-by-side Portage/Portuale scenarios | `portage-atlas` |
| plans, backlog, status headers, doc checkers | `portuale-docs-and-charter` |

Paths under `LLM/` that older text cites but the tree no longer has (finished
plans, reviews, `LLM/evidence/…`) are in the archive: see
[`LLM/ARCHIVE.md`](LLM/ARCHIVE.md). Do not repoint those citations. Humans start
with [`docs/architecture.md`](docs/architecture.md) and
[`docs/CONTRIBUTING.md`](docs/CONTRIBUTING.md).

## Rules that always apply

- **Ground behaviour in the charter**, the PMS, the EAPIs and the Devmanual,
  not in Portage's output. A difference from Portage matters only if the user
  is worse off. Prefer changes that remove code.
- **When scoping work, offer 2-4 candidates via `AskUserQuestion`**, one marked
  "Recommended", and re-open judgment calls instead of silently picking a
  default. Details: `portuale-next-slice`.
- **Commit and push only when explicitly asked**, as separate requests. One ask
  covers both repos. Commit title at most 72 characters, real newlines in the
  body, trailer `Co-Authored-By: <actual model name>`.
- **Two repos, one project.** `portuale` (code, unit tests, docs, `LLM/`) and
  the sibling `../pmtest` (contract suite, fixtures, bed, corpus). Same branch
  name in both, opened together; commits paired, pmtest first, each quoting the
  other; pushes together, pmtest first. A corpus bless
  (`PORTUALE_CORPUS_BLESS=1`) goes only in pmtest's commit. `fixtures/` here is a
  symlink to `../pmtest/fixtures`. Details: `portuale-slice-delivery`.
- **Backlog numbers** are global across tiers and never reused. Before filing,
  scan every tier: `grep -nE '^[0-9]+\. \*\*' LLM/backlog-tasks*.md`.
- **Supported Rust: the penultimate available release, stable, and shipped by
  Alpine.** `edition = "2024"` says nothing about the toolchain. Take the
  versions of `dev-lang/rust-bin` that `eix` lists, drop the live one (`9999`,
  no keyword), take the second newest, and if it is only `~amd64` walk down to
  the first `amd64` (stable) one. On 2026-12-05 the list ends `1.97.1 1.98.1 |
  ~1.99.0`: the penultimate is `1.98.1`, stable, so that is the answer. With no
  `~amd64` versions it would have been `1.97.1`.
  The musl build (`musl/Containerfile`) must be able to build it, so the
  supported version is the lower of that and the `rust` package of the latest
  *released* Alpine (not an `rc`, not `edge`). On 2026-12-05 Alpine 3.25.0
  ships `1.100.x` and Gentoo's rule gives `1.98.1`, so `1.98.1` binds (the
  musl build uses Alpine 3.25.0). Do not rely on language or library
  features newer than that. Re-evaluate when the owner announces a tree
  update or Alpine releases.
- **Verification before "done"**: `cargo fmt --check`, `cargo clippy --release
  --all-targets` (zero warnings), `cargo build --release`, `cargo test
  --release` (whole workspace; the tests run the built binary and panic at
  `crates/portuale/src/self_exe.rs` if it is missing or stale), then
  `scripts/pytest-parallel.sh` in `../pmtest` (the full suite takes minutes).
  `LLM/tools/gate.sh` runs all of it.
- **Merge-path safety gate**: any change to the merge path also needs a
  successful test merge of `sys-libs/glibc` and `app-shells/bash`
  (`portuale-ebuild-merge`). After resolver, merge-order, ebuild-phase or merge
  changes, or a big merge from another branch, also run the container bed
  (`differential-test-bed/run/l0-resolver.sh`; add
  `l1-merge-from-binpkg.sh` if merge behaviour changed).

## Long jobs, processes and disk space

Start every long job (suite, bed, corpus run, captures) through a named systemd
scope:

```
sh LLM/tools/scope/scoperun.sh <slug> <log> <cmd> [args...]   # run
sh LLM/tools/scope/ocgrep.sh   <slug> [pattern]               # RUNNING / STOPPED
sh LLM/tools/scope/ocstatus.sh <slug> <log> [hung_secs]       # STOPPED / HUNG / RUNNING
sh LLM/tools/scope/scopewait.sh <slug> [secs]                 # wait for it to end
sh LLM/tools/scope/ocstop.sh   <slug>                         # TERM then KILL
```

Never use `ps`, `pgrep` or `pkill -f` to decide whether a job runs or to kill
it (`LLM/tools/scope/README.md` says why). Before a run that writes a lot, run
`sh LLM/tools/check-work-space.sh`. A `/tmp` or `/var/tmp` that is a tmpfs must
be at least 50% free before a test starts. On any other filesystem that limit
does not apply, but never fill the disk: always leave at least 5 GB free. A full
suite run leaves about 11 GB in its `PMTEST_BASETEMP`; delete finished scratch
dirs only, never one a live run uses.

## Code comments

Short plain sentences for human readers: `///` summaries plus `# Errors` /
`# Panics`, `//` only for a non-obvious why, at most one
`// Portage: <file>, <function>` reference. **Never put a backlog number
(`#NNN`) in a comment.** History, item numbers, Portage citations and reasoning
go to `LLM/code-notes/<crate>/<path without src/ and .rs>.md` under
`## <kind> <symbol>`; run `python3 LLM/tools/code_notes_index.py` after adding a
notes file, and `LLM/tools/fact_coverage.py BASE FILE...` proves a comment edit
lost nothing. Read a symbol's note before changing the symbol. Details:
`portuale-code-conventions`.

## Graft — repo context graph

`graft/` indexes this repo. Use it before grepping or opening files:
`graft ask "<question>" --source` (understand/locate), `graft grep "<literal>"`
(every occurrence), `graft skeleton <file>` (a file's API), `graft callers
<symbol>` (add `--direction out` or `--depth N`), `graft map` (orientation).
After big code changes run `graft build`. Graft does not work in git worktrees:
use `grep -n` there, or run graft from the main checkout.
