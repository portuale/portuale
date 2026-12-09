BLOCK: 1
FIX: 2
NOTE: 4

## Findings
### B1 (BLOCK) Backlog numbers `#1025` in added Rust doc comments
- Where: `crates/portuale/src/remote/tests/list_installed.rs:375`, `:411`
- What is wrong: Both doc lines name `#1025` (`the read-only contract is the #1025 entry`; `the one-round-trip demand is the #1025`), breaking the Gate G forbidden pattern (`#[0-9]{3,}` on added Rust lines, runbook §1) and the batch rule of no backlog numbers in `.rs`.
- Evidence: `grep -n '#[0-9]\{3,\}' crates/portuale/src/remote/tests/list_installed.rs` prints `:375` and `:411`; `git diff -U0 -- '*.rs' | grep '^+' | grep -nE '#[0-9]{3,}'` prints nothing because the file is untracked (`??` in `git status --short`), so Gate G never scanned it.
- How to fix: Reword to `the entry's read-only contract` / `the entry's one-round-trip demand` (history belongs in `LLM/code-notes/`, which already records it).
### F1 (FIX) The "one connection" test exercises the shadow, not the listing
- Where: `crates/portuale/src/remote/tests/list_installed.rs:414-441`
- What is wrong: `list_installed_pulls_the_client_tree_once_and_reads_the_server_tree_directly` calls `load_vdb_shadow` (`:427`, `:435`), never `load_installed_list`, so a regression to N pulls inside the listing path would stay green.
- Evidence: Read `:414-441`: both placement arms call `load_vdb_shadow(&ctx, ...)` and assert on `pull_dir_calls()`; `load_installed_list` (`binpkg_flow.rs:196-218`) is never invoked in the test.
- How to fix: Call `load_installed_list(&ctx, control)` for both placements (keeping the `PLACED_CONFIG_ENV_LOCK` guard) and assert 1/0 `pull_dir` spawns, or assert both functions.
### F2 (FIX) The listing's exit-1 path has no test
- Where: `crates/portuale/src/remote/plan.rs:58-61`
- What is wrong: `run_list_installed`'s `Err` arm (placement/pull failure → stderr + exit 1) is a new exit code with no pinning test; every test in `list_installed.rs` asserts exit 0 or exit 2 only.
- Evidence: `grep -n 'Some(1)' crates/portuale/src/remote/tests/list_installed.rs` prints nothing; `run_list_installed` `:53-62` shows the untested `Err(message) → eprintln + ExitCode::from(1)` arm.
- How to fix: Add a test that fails the read (e.g. `--remote-vdb=client:/nonexistent`) and asserts exit 1 with the cause on stderr.
### N1 (NOTE) Process-flag ruling (a): the agent-test diff is additive-only
- Where: `crates/portuale-agent-proto/src/tests/mrg.rs` diff (`git diff -- crates/portuale-agent-proto/src/tests/mrg.rs`)
- What is wrong: Nothing — the premise is refuted. The only `-` line in the whole test-file diff is `const PINNED: [&str; 22]` → `[&str; 23]` (the specified pin extension, manager decision 4), plus one added `mrg_value` arm (`--remote-list-installed → None`) and 5 appended tests at `:619-723`. No other existing test body or expectation was touched.
- Evidence: `git diff -U3 -- crates/portuale-agent-proto/src/tests/mrg.rs | grep '^-' | grep -v '^---'` prints only the PINNED-length line; the 5 new tests failed in red before any production change (red.txt `:38-70`).
- How to fix: No fix needed.
### N2 (NOTE) Process-flag ruling (b): all 5 agent tests are red-proven and coupled
- Where: `LLM/evidence/02.1022-1028/1025/red.txt:12-27`, `:38-70`
- What is wrong: Nothing — each of the 5 fails without the production change, for the reason its behavior needs the change: `mrg_accepts_remote_list_installed_without_getbinpkgonly` got `not allowed for this job` (needs the `MRG_OPTIONS` row); the three combination refusals got `not allowed for this job` at index 2 (need the listing branches); `..._without_a_hostname` got `not allowed for this job` instead of `needs --remote-hostname` (needs the row + `other_remote` arm). The extended pin failed `22 vs 23` by design.
- Evidence: red.txt left/right assertion pairs `:34-36`, `:41`, `:48-49`, `:55-56`, `:62-63`, `:69-70`; all 6 green in green.txt `:12-33`.
- How to fix: No per-test Gate M beyond the standard revert is needed; the normal Gate M revert of `validate.rs` flips all 5 plus the pin together (the manager still runs Gate M per the loop).
### N3 (NOTE) Process-flag ruling (c): no duplication, decision-4 exception fully covered
- Where: `crates/portuale-agent-proto/src/tests/mrg.rs:619-723` vs `crates/portuale/src/remote/tests/list_installed.rs`
- What is wrong: Nothing — the 5 agent tests ARE the phase-T set (red report: `PINNED 22 → 23`, `mrg_value None arm`, `5 new listing tests appended`), not a second copy of it; they pin the agent layer (decision 4: row last, hostname gate, getbinpkgonly accepted-but-not-required, combination refusals, `MRG_CHANGES_COMMAND`, 23-long pin), distinct from the 11 binary-layer tests in `list_installed.rs`.
- Evidence: `validate.rs:700-704` row last, `:708-716` changes-command, `:816` getbinpkgonly exception, `:823-829` hostname gate; green.txt `:12-33` + `:41-51` all green.
- How to fix: No fix needed.
### N4 (NOTE) Documentation disagreements found (code wins, listed here)
- Where: `LLM/backlog-tasks.md:1084`; `crates/portuale/src/mrg.rs:1444-1452`; `docs/remote-merge.md:383`
- What is wrong: (i) The #1025 entry example still shows `--remote-list-installed --json`, but the code always prints JSON and ignores `--json` on this branch (owner decision 2026-12-08; entry not in the editable file list — manager to update). (ii) Runbook T shows key order `cpv,slot,repository,build_time`; the real printer emits alphabetical order (`build_time,cpv,repository,slot`, docs `:398`) because `serde_json` maps sort keys — tests compare parsed values so order is irrelevant. (iii) `preflight_only_remote` docstring (`:1444-1446`) does not mention the listing branch, though the listing shape also satisfies it (harmless: the branch ignores the flag). (iv) Docs table lists the option after `--remote-binpkg` while `OPTIONS`/`MRG_OPTIONS` place it last in the remote block — cosmetic only; the pin requires the code order, which holds.
- Evidence: `plan.rs:11-27` (branch ignores `json`); docs `:396-398` real line; `mrg.rs:1447-1452`; `validate.rs:700-704` + `PINNED` order.
- How to fix: Optional doc touch-ups only; (i) needs the manager's entry edit.

## Checklist
1. Every acceptance line of the backlog entry has a test, and the test names which line: PASS (sorted array, 4 field/missing-field rules, `[]`, 3 refusals, server tree, no client binary, one connection — each named by its test; exit-1 gap is item 5/F2).
2. Each new test fails when the production change is removed (reason + cite red evidence): PASS (11 binary + 5 agent + pin all fail by assertion in red.txt `:31-80`, `:105-292`; per-test coupling in N2; standard Gate M still to run).
3. No existing test changed its expectation: PASS (sole modified assertion is the specified 22→23 pin, extended in phase T and red-proven; N1).
4. No behaviour outside the entry changed: the diff has no unrelated hunk: PASS (phantom-row deletions `:368`/`:376`, `:285` fix, `:461` reword, `:546` kept, code-notes, `serde_json` move — all authorized by decisions 4–5).
5. Error paths: each new `Err` or exit code has a test and a clear message naming the cause: FAIL (F2: exit-1 read-failure arm untested; exit-2 refusals tested on both layers with combination-naming messages, exit 0/2 covered).
6. Comments and docs: no backlog numbers in `.rs`, "Portage" spelled right, the option table and `docs/` agree with the code: FAIL (B1: two `#1025` in `list_installed.rs:375,411`; spelling and table/docs otherwise agree).
7. Existing conventions: new functions with more than 3 parameters use an `*Args` struct; no `let _ = x;`; no new `unwrap` in production code; regexes compiled once: PASS (`VdbEntryArgs` struct; zero `unwrap`/`let _` in added production lines; no new regex).
8. The rule "when documentation and code disagree, follow the code" was applied and every disagreement found is listed in the report: PASS (N4 lists i–iv; code behavior verified by reading).
9. Item addition "reads only; nothing is written on the client, in the ledger or in `PKGDIR`": PASS (traced: `run_remote_cli:11-27` → `run_list_installed:50-63` calls only `control_dir`/`load_installed_list`/`installed_list_json`; no preflight, config placement, `ensure_client_binary`, ledger or `PKGDIR` write).
10. Item addition "one connection": PASS on behavior (client placement = one `pull_dir` = one spawn, `binpkg_flow.rs:208-216`, `ssh.rs:241-260`; server = 0 spawns), test coverage via proxy → F1.
11. Item addition "no new `unwrap` on a parse of a VDB file": PASS (`listing_field` uses `ok`/`map`/`filter`, `installed_list` uses let-else, `installed_list_json` uses `unwrap_or_else`; `grep unwrap binpkg_flow.rs` clean).
LLM/evidence/02.1022-1028/1025/review-1.md
