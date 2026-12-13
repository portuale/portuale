# Working in portuale

Rust workspace, one crate per directory under `crates/`. `portuale` is the main
binary (emerge, ebuild, mrg, portageq). `sestante` holds the gentoolkit-style
applets. `portage-*` are the libraries (`portage-repo` repository and resolver,
`portage-profile` make.conf and profiles, `portage-vdb` the installed database,
`portage-fetch` fetching and Manifests, `portage-binpkg` binary packages).
`portuale-agent` and `portuale-agent-proto` are the privileged agent and its wire
protocol.

## Edit early

The most common way to fail here is to keep reading and never change anything.
Make your first edit to a non-test source file within your first 15 tool calls,
even a rough one, then compile and refine it. After that, never read more than
five files in a row without editing or running the tests.

## How to work on a change

1. The title may end in `(#NNN)`. Read that backlog line first:
   `grep -n '^NNN\. ' LLM/backlog-tasks*.md`. It says what is wanted.
2. Before changing a file, read its note if there is one:
   `LLM/code-notes/<crate>/<path without src/ and .rs>.md`.
3. Find the existing tests next to the code (`src/tests/<module>.rs`,
   `src/<module>/tests/`, or `crates/<crate>/tests/`) and read how they check
   things. The judging tests are written in the same style and check exact
   behaviour and exact messages.
4. Implement every behaviour the title implies, error and edge cases included,
   not only the main path. A change that does half of it still fails.
5. Where Portage defines the behaviour, do what Portage does.
6. Add tests for the new behaviour in the crate's own test files.
7. Run only the tests of the crate you changed: `cargo test -p <crate>`. A whole
   workspace run takes many minutes.

## Rules

- Do not commit. Do not use the network.
- Some tests fail here regardless of your change (they need `/pmtest` writable or
  a Portage checkout). Compare with the failures before your change.
- You have about 30 minutes. Make the change early, then verify; do not spend the
  time on environment problems.
- Comments are short plain sentences about why, never a backlog number.
