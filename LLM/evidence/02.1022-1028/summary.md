# Batch summary: ponte items #1023, #1028, #1024, #1022, #1025, #1027

Branch `backlog/1022-1028-ponte` (portuale; pmtest branch exists for pairing,
no pmtest half in this batch). Runbook `LLM/02.1022-1028-ponte-runbook.md`.
Baseline 2026-12-08 (`LLM/evidence/02.1022-1028/baseline-failures.txt`):
workspace 1565 passed, 2 failed — both pre-existing environment xattr-order
failures (`helpers::xattr::tests::oracle_dump_argv`,
`helpers::xattr::tests::oracle_dump_two`); all later Gate G reports compare
by these names.

## #1023 — ledger keeps 50 lines (IMPL-B ds-flash, REV-A muse-spark-ro)

- Files changed: `crates/portuale/src/remote/ledger.rs` (+`LEDGER_KEEP: usize
  = 50`, rotation uses it, four doc comments 10→50),
  `crates/portuale/src/remote/merge_flow.sh` (`tail -n 10`→`tail -n 50`),
  `crates/portuale/src/remote/tests/ledger.rs` (rename to
  `..._fifty_lines` + new `..._ten_line_file_only_when_over_fifty`),
  `crates/portuale/src/remote/tests/merge_script.rs` (new
  `merge_flow_rotates_the_client_ledger_to_fifty_lines`),
  `docs/remote-merge.md` (§8 last 10→last 50).
- Tests: 3 new, red by assertion (`red.txt`), green after (`green.txt`).
- Gate G: 1567 passed (+2 net), only the 2 baseline-named failures (`gate.txt`).
- Review round 1 (REV-A): BLOCK 0, FIX 0, NOTE 3 (`review-1.md`). No fix round.
- Mutation: all 3 fail with production reverted, pass restored (`mutation.txt`).
- Gate D: doc_status 106 (baseline count, item unnamed), check_links 91
  pre-existing, none in remote-merge.md.
- Notes left: (N1) rename-with-new-expectations is the runbook-ordered red
  test; (N2) `remote-merge.md:473,517,519` "last-10" stay as slice-5 history,
  code wins; (N3) loose `tail -n 50` match is runbook-exact, hardening optional.
- Doc/code disagreements: N2 only, listed in review.
