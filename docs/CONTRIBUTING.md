# Contributing

Build and test from the repo root. Agent working material lives in `LLM/`.

## Build and test

```sh
cargo build --release
cargo fmt --check
cargo clippy --release --all-targets
cargo test --release
```

Clippy must report zero warnings.
Build before testing: the unit tests in `crates/portuale` run
`target/release/portuale`, which `cargo test` does not rebuild.
`LLM/tools/gate.sh` runs all of the above plus the contract suite.

## The pmtest sibling checkout

The black-box contract suite, the health checker, the fixtures, and the
differential test bed live in the sibling `pmtest` repository, next to this
checkout. `fixtures/` here is a symlink into its fixture tree, so the Rust
tests and the contract suite read the same files. A checkout without the
sibling beside it cannot run the tests.

What counts as correct is set by the charter ([`charter.md`](charter.md)),
the PMS and the Devmanual, not by what Portage prints. Two checks follow
that rule:

- `pmtest/pytests-contract-suite/health_checker.py` checks a plan (the
  `emerge --pretend -v --json` output) against charter properties 1
  (dependencies hold), 2 (order is legal), 3 (newest visible versions) and,
  for a removal plan, 4 (linked libraries are kept). It is written from the PMS
  and shares no code with portuale or Portage. With `--installed ROOT` it checks
  properties 1 and 4 on the system a real merge left behind (the L1 bed does
  this before and after each merge). Property 5 (messages help) has no checker
  yet.
- `pmtest/differential-test-bed/run/l0-health.sh` runs it on every L0 plan
  of a real Gentoo tree in a container. Portage is not run.

The contract suite, the pinned outputs and the harvested corpus record what
Portage printed. They are a regression and comparison tool: a difference from
Portage is a prompt to look, not by itself a bug. Never edit the suite to
make a package manager pass; fix the package manager, or change the
expected value for a stated reason.

## Code expectations

- Code must be readable by humans. Comments and documentation are in
  international English (`LLM/` is the exception).
- Functions have a clear behaviour and are small enough to hold in the head.
- The supported Rust toolchain is the penultimate available `dev-lang/rust-bin`
  release, walked down to the first stable (`amd64`) one if that is `~amd64`
  (the live `9999` is ignored), capped by the `rust` package of the latest
  released Alpine, which the musl build uses. On 2026-12-05 that is 1.98.1
  (Alpine 3.25.0 ships 1.100.x). Independent of
  `edition = "2024"`. Details: `AGENTS.md`, "Rules that always apply".
- Less code is better. A change that improves features and also shrinks the
  code (tests excluded) is worth more than one that only adds code.

## Version numbers

portuale's version number stays derived from Portage's release. The
Portage-dependent part is updated when Portage is, after checking what
changed since the previous version:

- MAJOR = Portage MAJOR × 100 + Portage MINOR.
- MINOR = Portage PATCH.
- PATCH is a sequence number. 0 means the move to this Portage release
  has started and what changed in Portage is not yet checked. 1 and above are releases
  fit for installing packages.

The full Portage version sits in the workspace `Cargo.toml` under
`[workspace.metadata.portuale]` as `portage-version`. Portage's fourth
digit (fix releases such as 3.0.82.2) is ignored by the scheme: moving to
such a fix release bumps portuale's PATCH instead. So Portage 3.0.84 gives
portuale 300.84.0, and 300.84.1 once
it is fit for installing packages.

## Comment policy

- Public items get short `///` summaries, plus `# Errors` and `# Panics`
  where they apply.
- `//` comments explain only a non-obvious why, in one or two lines.
- Where behaviour is surprising without it, add one short
  `// Portage: <file>, <function>` reference.
- Long context goes to the notes file
  `LLM/code-notes/<crate>/<path without src/ and .rs>.md`,
  under a `## <kind> <symbol>` heading.
- After adding a notes file, run `python3 LLM/tools/code_notes_index.py`.

## Commit policy

- Title: `<what changed>: <short description>`.
- Body: a wrapped paragraph explaining the why and what grounds it (the charter, the PMS, or the Portage
  source consulted).
- Commits are paired across the two repos (see `AGENTS.md`,
  "Two repos, one project"): the product change lands here, fixtures and
  contract pins land in `pmtest` on a same-named branch, and the two
  messages quote each other.

## Dependency tokens

- A new `portage_dep::parse_atom(` on a dependency token uses
  `portage_repo::parse_dep_atom(token, "<site>")`, which counts a skipped token.
- Where skipping is intended, keep `parse_atom` and add `// drop-ok: <reason>` on the
  same or the preceding line; the test `every_dep_atom_parse_is_counted_or_justified`
  enforces this.
- `PORTUALE_REPORT_UNPARSED_DEP_TOKENS=1` prints the total and the per-site counts.

## Function size and argument structs

Keep functions short and calls readable.
A function taking more than five parameters takes one `<Fname>Args` struct
built with named fields (see `clippy.toml`).

## Recurring-issue checks

- A new `Atom` or `Candidate` field fails to compile in `candidate_hits` or
  `Candidate::match_str` until it carries a census marker (`read:` or `field-ok:`).
- A new grammar feature gets a row in `GRAMMAR` (`pytests-contract-suite/grammar_registry.py`,
  pmtest) with a resolvable and an unsatisfiable case.
- A new backlog entry above #493 gets an `Oracle:` or `Premise:` line; `doc_status_check.py` checks it.
- Before a commit, run `LLM/tools/pair_check.sh` and `python3 LLM/tools/doc_status_check.py` by
  hand when `LLM/tools/gate.sh` is not running.
