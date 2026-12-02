---
name: portuale-next-slice
description: Use when the owner says "next slice" or asks to scope the next piece of work in portuale — grounding candidates in real code, offering 2-4 choices, adding fixtures and tests, updating docs, running the verification pass, and committing. Load it at the start of a slice; `portuale-slice-delivery` has the operating detail (S0, planning, gates, close-out).
---

# The "next slice" workflow

The owner says **"next slice"** (or "scope the next slice") and expects this
rhythm every time.

1. **Ground candidates in real code, not guesses.** Grep for the actual
   scope-cut / TODO / "deferred" doc comment. For a user-visible health problem,
   start from the charter's properties (a failing check, a wrong plan, a
   misleading message). Portage's `lib/portage` / `lib/_emerge` source shows how
   a problem was solved; it is not a spec. Many slices come from a doc comment
   whose "still out of scope" wording is stale, or a backlog entry that `git log`
   shows already shipped. A difference from Portage is not a candidate by itself
   (step 4).
2. **Offer 2-4 concrete candidates with `AskUserQuestion`**, one marked
   "Recommended", each with a short source-grounded rationale. The owner picks.
3. **Re-open judgment calls that surface during implementation** instead of
   silently taking a default. If a slice conflicts with a hard constraint (for
   example contract-suite determinism), stop and say so.
4. **Ground expected behaviour in the charter, not in Portage's output.**
   Expected behaviour comes from the PMS, the EAPIs, the Devmanual and the
   charter's health properties; where those are silent, the owner decides.
   Portage's output (the container bed, this host's `emerge`, upstream
   `lib/portage/tests/resolver/`) is a comparison and a hint, and a test's
   docstring names which source it uses. Do not file or fix a difference from
   Portage as such: it matters only if the user is worse off (wrong packages, an
   order that breaks a build, a misleading message). Do not copy confirmed
   Portage bugs (`LLM/portage_bug_list_2026-11-07.html`); record suspicious
   behaviour in `LLM/portage-quirks.md`. Prefer changes that remove code.
5. **Add fixtures by hand** under `fixtures/repo/…` plus
   `metadata/md5-cache/…`. There is one fixture tree and it lives in pmtest
   (`fixtures/` here is a symlink to `../pmtest/fixtures`), so the file belongs
   in pmtest's commit while the Rust tests read it through the symlink. Check
   for name collisions first. A fixture that passes without isolating the new
   behaviour is worse than none.
6. **Add tests.**
   - pmtest: a `CASES` entry (Rust exit code; the output invariants in
     `pytests-contract-suite/test_output_invariants.py` run over it
     automatically) and a pinned-output test in
     `pytests-contract-suite/test_emerge_pretend_contract.py`.
   - portuale: a Rust unit test in the relevant crate.
   - Real-execution features get Rust fixture-driven end-to-end tests instead.
   - If an output in the harvested corpus (`pytests-contract-suite/corpus/`)
     moves, the run reports `corpus drift`: review it, then accept with
     `PORTUALE_CORPUS_BLESS=1` in pmtest's own commit.
7. **Update the docs.** Append a paragraph to `LLM/what-this-proves.md` (never
   rewrite earlier ones except to correct a stale claim) with a runnable,
   live-verified example. Update `LLM/scope-backlog.md` if the slice closes or
   changes an open entry. Other docs only if the slice made them stale.
8. **Run the full verification pass.**
   - Here: `cargo fmt --check`, `cargo clippy --release --all-targets` (zero
     warnings), `cargo build --release`, `cargo test --release` (whole
     workspace; the tests run the built binary and panic at
     `crates/portuale/src/self_exe.rs:56` if it is missing or stale).
   - In `../pmtest`: `scripts/pytest-parallel.sh` (8 workers; it rebuilds the
     binary itself; `JOBS=n` changes the workers, extra arguments go to pytest;
     a plain `python3 -m pytest pytests-contract-suite -q` is the serial
     fallback). Expect minutes, not seconds, on the current ~5200-test suite.
   - Periodically, and always after a big merge or a change to the resolver,
     merge order, ebuild phases or merge code: the container bed
     (`differential-test-bed/run/l0-resolver.sh`, plus `l1-merge-from-binpkg.sh`
     if merge behaviour changed). A difference is a hint to judge against the
     charter, not a failure by itself.
   - Merge-path changes also need the glibc+bash gate (see
     `portuale-ebuild-merge`).
   - `LLM/tools/gate.sh` runs the whole pass (see `portuale-slice-delivery`).
9. **Commit and push only when explicitly asked**, each as a separate later
   request, never implied by finishing a slice. One ask covers both repos. Title
   `<what changed>: <short description>`, at most 72 characters; a wrapped body
   with real newlines explaining the *why* and what it is grounded in (the
   charter property, the PMS/EAPI/Devmanual text, or the Portage source learned
   from); trailer `Co-Authored-By: <actual model name>`. Commit pmtest first;
   the portuale message quotes the pmtest short sha.
10. **Track slices as tasks**, one per shipped slice, `completed` only once
    step 8 is green and the docs are updated.
11. **Close a multi-slice plan in one commit.** When the last slice of a
    `LLM/<tier>.<nnn>-*.opus.md` plan lands, the same commit that flips its
    `backlog-tasks.md` entry to `DONE <date>` must also flip the plan file's own
    `Status:` header from `proposed` to `done <date>` (slice range, branch,
    commits). A plan left saying "proposed" after it shipped is the most
    misleading staleness this repo produces. In the same commit, correct any
    cited hash that a rebase changed (cite hashes reachable from `main`), and
    give every deferred residue a real, free backlog number.

## Presenting a decision to the owner

When the owner asks for help deciding ("aiutami con un diagramma", "presentami
#N e decidiamo insieme"):

- Answer in the owner's language, one item at a time: the problem in two
  sentences, the options, your recommendation, and what each option costs.
- Draw the dependency or ordering when it carries the decision: a DOT graph with
  different edge styles for BDEPEND, PDEPEND and the rest, or a small table for
  slot and version choices. The `dot` command is documented in the graph crate's
  README.
- Name what is known and what is guessed, and the check that would settle it.
- Ask everything that blocks in one batch, early; the owner decides once and then
  may leave you working (commits allowed, no push) until the work is done.
- Record the decision in the plan or backlog entry, with its date.

## Overnight and unattended work

A grant such as "vado a dormire, scope 806, review, commit when green, then try
807" is bounded: commit per task once the verification is green, no push, review
each result yourself or by the named reviewer before the commit, and if a step
fails document the failure and return to the previous branch. Do not widen the
scope of the grant and do not reuse it for the next night.
