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

## #1028 — two remote runs share one server (IMPL-B ds-flash, REV-A muse-spark-ro)

- Research (`research.md`): `.partial` path shared (no hostname), binhost
  `Packages` cache written in place, control dir shared but socket files per
  remote host, ledger files per hostname, harness notes for the S0 test.
- S0 experiment (`red.txt`): `two_remote_runs_for_two_hosts_share_one_pkgdir`
  18/20 — race OBSERVED (loser: `downloaded size 18446744073709551615 != index
  SIZE 5131`, winner renamed `.partial` away mid-verify).
- S1 round 1 STOPped by manager: unique-temp breaks five tests pinning the
  `<file>.partial` contract (runbook rule 4); manager chose the runbook's
  second option (lock).
- S1 round 2 (`green.txt`): `PortageLockfile::acquire_new_lockfile(&final_dest)`
  across fetch+verify+rename in `download_and_verify` and
  `fetch_remote_binpkg_for_pretend`, with reuse of a verified final; deterministic
  second test (`a_second_download_reuses_the_verified_final...`, red-then-green);
  S0 pin 20/20 (twice); five `.partial` tests green; docs line added.
- Review round 1: BLOCK 0, FIX 3, NOTE 4 (`review-1.md`). Fix round (`fix-1.md`):
  F1 rephrase, F2 deterministic `create_dir_all` error test, F3 EACCES-only
  fallback to lock-free reuse + read-only test + code note.
- Review round 2: BLOCK 0, FIX 0, NOTE 5 (`review-2.md`, incl. carried manager
  notes N2 atomic-cache-write follow-up and N4 backlog stamp).
- Gate G x2: 1569 then 1571 passed (+2+4 vs baseline), only the 2 baseline-named
  failures (`gate.txt`).
- Mutation (`mutation.txt`): reuse test deterministic FAIL without fix; S0 pin
  1/20 FAIL with race signature on unfixed binary (first 20x block hit the
  `self_exe` staleness guard, documented); F2/F3 reds in `fix-1.md`; all green
  with fix restored.
- Files: `emerge_getbinpkg.rs` (+lock, +reuse, +fallback, +2 tests),
  `remote/tests/two_hosts.rs` (new: S0 pin + reuse test, `mod` line),
  `docs/portuale-agent-network.md` (several-agents sentence),
  `LLM/code-notes/portuale/emerge_getbinpkg.md` (decision record).
- Carried: #1029 (atomic binhost `Packages` cache write, from review N2).
- Doc/code disagreements: none (N2 explicitly deferred with rationale).
