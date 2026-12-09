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

## #1024 — preflight per check, `--json`, exit 255 (IMPL-A muse-spark, REV-B ds-flash-ro)

- Research (`research.md`): six gates, result type was `(failures, warnings)`
  with no per-check structure; `is_transport_error` (ssh 255) flattened to
  String; `--json` refused (exit 2) for preflight-only; pmtest pins text bytes.
- T (`red.txt`): 5 new tests, 4 fail by assertion (a per-check lines, b fail+1,
  c JSON object, d 255+JSON), (e) real-run-unreachable-keeps-1 green already.
  serde_json dev-dep added (manager-authorized, `= "1"` like the workspace).
- C (`green.txt`): structured checks, `PreflightJsonArgs`, typed
  `PreflightError` (no message matching), 255 only preflight-only, `--json`
  routed for preflight-only, docs (exit list, option row, preflight section).
- Review 1: BLOCK 1 (guard bypass unpinned), FIX 4, NOTE 5. Fix 1: B1 bare
  `--json` + guard-term mutation proof; F1 pretend exclusion; F2 help text; F3
  key-order + escaping; F4 Args struct; N1/N2 docs sentences.
- Review 2: BLOCK 0, FIX 0, NOTE 3 (N1 binary-gate line, N2 --pretend clause,
  N3 --status exemption). Fix 2 (docs-only + help string).
- Review 3: BLOCK 0, FIX 0, NOTE 1 (residual pre-existing help wording).
- Gate G x3: 1576 then 1577 passed (+6 vs baseline), only baseline failures.
- Mutation: full revert does not compile (F3 unit test calls the new API —
  non-vacuous by construction); behavior non-vacuity via red.txt + B1 surgical
  mutation; all green restored.
- pmtest half FIRST: `69ac735` (unreachable test 1→255 + rename, owner-authorized).
- Exact final hashes: #1023 `6cec8b8a`, #1028 `67c0c3fa` (docs cite the
  pre-amend code hashes; those objects exist but are dangling — record the
  finals here; no more amends to closed items).

## #1022 — the agent admits an `mrg` job class (IMPL-A muse-spark, REV-B ds-flash-ro)

- Research (`research.md`): end-to-end wiring; 21 `remote_*` table (manager-verified
  complete); `parse_recognized` uses the emerge table (dedicated mrg table needed,
  never in `ALLOWED`); three `JobClass` exhaustive matches; `user_extra` rule;
  `split_program` words; phantom doc rows correctly excluded. Owner Q1
  target/behaviour, Q2 mirror-runtime, Q3 hostname-required; T-answers recorded.
- T (`red.txt`): 12 tests (11 proto + 1 runner), all fail by assertion
  (`program not allowed`).
- C (`green.txt`): `JobClass::Mrg`, `validate_mrg` + `MRG_OPTIONS`, required
  `--getbinpkgonly`, Q1 pre-table check, Q3 hostname gate, kind checks,
  `split_program` arms, threat-model section, code note. Two green.txt OWNER
  QUESTIONs (allowlist_file, wording) judged by review.
- Review 1: BLOCK 0, FIX 5 (refusal coverage, auth test, Portage citation, Args
  struct, attacker-table x-ref), NOTE 7. Fix 1: F1 (five already-covered +
  honest record), F2 auth-crate test, F3, F4 `MrgValueArgs`, F5, N1 `=` form,
  N2 leading-dash refusal (red-proven), N5 note accuracy. N3 pinned-shape kept;
  N4 deferred to #1025 S0; N6 phantoms attached to #1025 docs.
- Review 2: BLOCK 0, FIX 0, NOTE 5 — APPROVED.
- Gate G x2: proto 59 passed; agent lib/runner green; workspace 1577 passed,
  only baseline failures.
- Mutation: 17 proto + runner FAIL without fix; F2 surgical (arms reverted,
  test kept) FAILs by assertion; all green restored.
- Exact final hashes: #1024 `1a0e6f17` (pmtest `69ac735`).

## #1025 — `--remote-list-installed` read-only listing (IMPL-A muse-spark, REV-B muse-spark-ro)

- Research (`research.md`): VdbShadow lacks the fields; field files confirmed
  on host VDB; refusal mechanism copied from plan.rs guards; server path reuse;
  1-connection design; class exception option (b); phantom rows confirmed.
  Manager decisions 1-5 recorded (InstalledDb reads, test hook in ssh.rs,
  missing-field rules, agent exception, phantom cleanup).
- T (`red.txt`): 11 binary + 5 agent tests + pin 22→23, all fail by assertion.
  OWNER Qs answered (pin last, ACCEPT getbinpkgonly combo, refusal strings,
  serde_json to [dependencies]).
- C (`green.txt`): reader + printer, option + guards (exit 2), listing branch,
  always-JSON, agent exception, phantom deletions, docs + example.
- Gate G round 1: FAILED on temp_dir_keep_scan (new production `.keep()`).
  Fix 1: guard returned instead. Round 2: FAILED on no_hand_built_vdb_paths
  (open_vdb_dir call shape). Fix 2: bind `dir` first (allowlisted shape).
  Round 3/4: green — 1589 passed, only baseline failures.
- Review 1: BLOCK 1 (backlog numbers in new .rs — also: manager Gate G now
  scans untracked files), FIX 2 (connection test target, exit-1 test), NOTE 4.
  Fix round: B1 reword, F1 retarget (honest already-covered), F2 exit-1 test.
- Review 2: BLOCK 0, FIX 0, NOTE 1 (manager-owned entry example) — APPROVED.
- Mutation: listing agent tests + pin FAIL without the row; binary tests
  compile-error without the reader (coupling); 6 kind tests pass with and
  without (shared logic — reviewer ruled in round 2); all green restored
  (12 + 22; one staleness-guard false alarm documented and cleared).
- Exact final hash: #1025 `9fb0e84c` (filled at commit).

## #1027 — remote run events on `PORTUALE_EVENT_FD` (IMPL-A muse-spark, REV-B muse-spark-ro)

- Research (`research.md`): all six reasons mapped with file:line + exact
  messages; host_key_changed has NO detection (confirmed by grep) but stderr
  IS available at failure points (no STOP); event style + no-op sink documented.
- T (`red.txt`): 11 tests fail by assertion (missing remote_* lines); text
  controls green. Two manager decisions recorded (failing-unit attempt,
  harness duplication accepted).
- C (`green.txt`): closed `RemoteErrorReason` enum + `other`, typed + marker
  classification, four emitters, schema docs with examples. Failing-unit TRY:
  real `failed`+`other` via forged SIZE under --keep-going; `skipped:` never
  triggered (required_by empty → filed #1030). OWNER Q1-Q3 answered.
- Review 1: BLOCK 0, FIX 2 (warn-path emission, stale entry), NOTE 4.
  Fix 1: emission moved to fail-hard sites + red-first warn-path test
  (hung once on test-drain bug, then assertion-red, then green).
- Review 2: BLOCK 0, FIX 1 (manager-owned entry update), NOTE 4 — APPROVED.
- Gate G x2: events 11→12, remote:: 107→108, workspace 1600→1601, only
  baseline failures.
- Mutation: full revert → compile errors (API coupling); surgical revert
  (emissions only) → 11/12 fail by assertion (warn-path absence test passes
  by design); restored 12/12 green (one self_exe staleness false alarm
  cleared by rebuild).
- Exact final hash: #1027 `5445f099` (filled at commit).

## Batch close

All six items DONE on branch `backlog/1022-1028-ponte` (no push, per grant).
pmtest branch `backlog/1022-1028-ponte`: one commit `69ac735` (unpushed).

Portuale commits (in order):
- `6cec8b8a` #1023 ledger 50 (code+evidence+closeout amended in)
- `67c0c3fa` #1028 lock (code+evidence+closeout amended in)
- `1a0e6f17` #1024 preflight + `1b2a1fbe` close-out (hash-exact convention
  from here on: backlog/proof cite final hashes, close-out committed forward)
- `eb1d6970` #1022 agent class + `d9144965` close-out
- `9fb0e84c` #1025 listing + `66a983e0` close-out
- `5445f099` #1027 events + `1bf24b7b` close-out

pmtest final suite (2026-12-09): 5229 passed, 3 failed — all three
environmental/pre-existing, none reachable from this batch's diff:
- `test_standalone_ebuild_package_applies_per_entry_binpkg_compress`:
  EACCES on `/var/tmp/portage/dev-libs` (`portage:portage`-owned).
- `test_ebuild_network_sandbox_gives_src_phases_a_fresh_network_namespace`:
  host netns carries tunnel interfaces (`tunl0 gre0 …`), test expects `lo` only.
- `test_pkgdir_scan_reads_a_multi_instance_xpak_from_the_cat_pn_subdir`:
  passes in isolation; full-suite CorpusDrift flake under parallel load.

Residues filed: #1029 (atomic binhost Packages cache write, from #1028 N2),
#1030 (binary-plan required_by triage, from #1027 probe).
Phantom doc rows (`--remote-keep-workdir`, `--remote-jobs`) removed in #1025.
Convention change for this batch: Gate G forbidden scan covers untracked
`.rs` files too (review-1 #1025 caught a miss).
