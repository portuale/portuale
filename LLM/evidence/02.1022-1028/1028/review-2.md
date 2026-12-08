BLOCK: 0
FIX: 0
NOTE: 5

## Findings
### F1 (FIX, round-1) forbidden word "real" gone from new text — CLOSED by change
- Where: `crates/portuale/src/remote/tests/two_hosts.rs:52`, `crates/portuale/src/emerge_getbinpkg.rs` added hunks
- What is wrong: Nothing anymore.
- Evidence: `git diff -U0 -- '*.rs' | grep '^+' | grep -inw real` returns nothing (rc=1); `grep -inw real crates/portuale/src/remote/tests/two_hosts.rs` returns nothing (rc=1). The `run_host` doc comment now reads "Spawn one `mrg` subprocess run for `host`, ...". The remaining `real` hits in `emerge_getbinpkg.rs` (lines 3052, 3093, 3294, 3396, 5121‑5659, e.g. "real's stale-index pair", `refresh_real_merge_*`) are pre-existing lines outside every added hunk — the added-lines grep proves none of them was introduced by this item.
- How to fix: No action.

### F2 (FIX, round-1) deterministic `create_dir_all` failure test — CLOSED by change + fails-before evidence
- Where: `crates/portuale/src/emerge_getbinpkg.rs` new test `download_and_verify_names_the_uncreatable_destination_directory`
- What is wrong: Nothing anymore.
- Evidence: The test stands a regular file where the destination parent must be created, so `create_dir_all` fails even as root (ENOTDIR), and asserts the error starts with `"<parent>: "` and never mentions `.portage_lockfile`. Fails-before is shown in `fix-1.md` ("Raw — F2 red"): with the round-1 `create_dir_all` hunk removed the same test fails by assertion (`the error names the uncreatable directory, got: ...dev-libs/.pkg-1.0.tbz2.portage_lockfile: Not a directory (os error 20)`); restored, it is green (`fix-1.md` "Raw — F2 green", `ok. 1 passed`). The production message is `format!("{}: {e}", parent.display())`, so the path is named.
- How to fix: No action.

### F3 (FIX, round-1) read-only reuse regression — CLOSED by change + test + code note
- Where: `crates/portuale/src/emerge_getbinpkg.rs:2512-2518` (`lock_dir_refuses_lockfile`), `:2604-2620` (EACCES-only fallback in `fetch_remote_binpkg_for_pretend`), new test `pretend_fetch_reuses_a_verified_final_in_a_read_only_download_dir`, `LLM/code-notes/portuale/emerge_getbinpkg.md` `## fn fetch_remote_binpkg_for_pretend`
- What is wrong: Nothing anymore.
- Evidence: The lock result is matched, not `?`-propagated: `Ok` keeps the lock-across-fetch/verify/rename; `Err(e)` with `lock_dir_refuses_lockfile(&e)` (exact suffix `(os error 13)`, i.e. EACCES only) falls back to lock-free reuse of an already-verified final and returns the original `Err(e)` otherwise; any other `Err(e)` returns immediately — so a genuinely broken lock (ENOTDIR, EROFS, flock failure) still surfaces. Fails-before is shown in `fix-1.md` ("Raw — F3 red"): with the fallback removed the new test fails by assertion (`...portage_lockfile: Permission denied (os error 13)`); final tree green ("Raw — F3 green"). The code note records the decision verbatim: read-only dir admits no concurrent writer, errno is matched, genuinely broken locks surface, and the `String` error forces the errno-marker shape. `download_and_verify` needs no symmetric fallback: pre-lock it always fetched (round-1 review established it always wrote), so a read-only dir failed there before and after — no regression, only an earlier path-naming error.
- How to fix: No action.

### N2 (NOTE) carry-over from round-1 N2: torn `Packages` cache write left unfixed — still OPEN, manager-owned
- Where: `crates/portuale/src/emerge_getbinpkg.rs:653-657`, round-1 `research.md` §2
- What is wrong: Nothing to change in this item; the two-writers-one-cache interleaving is real but out of the observed-failure scope (S0 named only the `.partial`; the fetched text is parsed into the in-memory overlay before the best-effort write). Still needs an explicit follow-up so it is not silently dropped.
- Evidence: Unchanged since round 1; no hunk in this diff touches the cache write path.
- How to fix: Manager to file/carry the atomic-cache-write follow-up on close-out.

### N4 (NOTE) carry-over from round-1 N4: backlog #1028 still has no observation stamp — still OPEN, manager-owned
- Where: `LLM/backlog-tasks.md` #1028 entry vs runbook Item 2 Docs step
- What is wrong: The runbook asks to update #1028 with what was observed; the diff still touches no backlog line (correct per the batch edit-scope rule — workers may not edit it).
- Evidence: `git status --short` / `git diff --stat` list only code-notes, `emerge_getbinpkg.rs`, `remote/tests/mod.rs`, the docs sentence, and untracked test evidence; no backlog file.
- How to fix: Manager to stamp #1028 with the S0 race evidence, the lock decision, and the N2 carry-over on close-out.

### N5 (NOTE) the two new unit tests carry no inline Portage file:line cite — grounding lives in notes + report
- Where: `crates/portuale/src/emerge_getbinpkg.rs` new tests `download_and_verify_names_the_uncreatable_destination_directory`, `pretend_fetch_reuses_a_verified_final_in_a_read_only_download_dir`
- What is wrong: Nothing blocking; the worker rule asks for a Portage cite in each new test's docstring, and these two pin new portuale-side plumbing (the `create_dir_all`-before-lock message, the EACCES fallback) for which the message/fallback shape has no direct Portage counterpart. The grounding is documented instead in the code note (BinpkgFetcher distlock `77-79`, `ensure_dirs`-before-`distlock`) and in `fix-1.md` (`bintree.py gettbz2`, `BinpkgFetcher.py ensure_dirs`).
- Evidence: `sed -n '4310,4430p' crates/portuale/src/emerge_getbinpkg.rs | grep -n 'Portage:'` returns nothing; the two `two_hosts.rs` tests do carry cites (`two_hosts.rs:115,270`).
- How to fix: Optional — add one `// Portage:` line to each unit test pointing at the already-cited sources; alternatively accept notes+report as the grounding.

### N6 (NOTE) the F3 read-only test pins the fallback only when the suite runs as non-root
- Where: `crates/portuale/src/emerge_getbinpkg.rs` new test `pretend_fetch_reuses_a_verified_final_in_a_read_only_download_dir` (mode `0o555` dir)
- What is wrong: Nothing blocking. As root, `CAP_DAC_OVERRIDE` lets the lock file be created in a `0555` directory, so the fallback branch is never taken — yet the test still passes (lock succeeds, verified final reused under lock, lockfile unlinked on drop). I.e. as root this test passes with and without the fix; its red depends on running as non-root.
- Evidence: By code reading of the fallback (`Ok(lock)` arm reuses under lock identically) plus the `fix-1.md` red showing EACCES, which proves this environment runs the suite as non-root, where the pin is genuine.
- How to fix: No action required while the suite runs non-root; if a root-run suite ever appears, harden with an ENOTDIR-style parent (as the F2 test does) instead of a mode bit.

### N7 (NOTE) symmetric error sites have no direct pin — covered by reading + mutation output, no action
- Where: `fetch_remote_binpkg_for_pretend` `create_dir_all` hunk (`:2578-2580`), the `Err(e)`-without-verified-final return (`:2617`), non-EACCES lock surfacing (`:2619`)
- What is wrong: Nothing blocking. Only `download_and_verify`'s `create_dir_all` has the deterministic F2 test; the identical pretend-path hunk, the EACCES-with-no-verified-final return, and non-EACCES lock surfacing are verified by code reading, with the F2 red output (`...portage_lockfile: Not a directory (os error 20)`) additionally demonstrating that a non-EACCES lock error surfaces with the lock path named.
- Evidence: `git diff -U0` shows the three sites; only one `create_dir_all` pin test exists; all three sites format errors as `"<path>: <io error>"`.
- How to fix: No action; a second one-liner test for the pretend-path parent would be pure symmetry.

## Checklist
1. Every acceptance line of the backlog entry has a test, and the test names which line: PASS (S0 line → `two_remote_runs_for_two_hosts_share_one_pkgdir`; S1 race-fix line → `a_second_download_reuses_the_verified_final_instead_of_refetching`; docs line → `docs/portuale-agent-network.md` hunk matching the runbook sentence word for word; numbers live in the IMPL-B report, none in `.rs` — added-lines backlog-number grep rc=1).
2. Each new test fails with the fix removed: PASS (F2 test: deterministic red in `fix-1.md` with hunk removed; F3 test: red with fallback removed; reuse test: deterministic red at `two_hosts.rs:312` pre-fix per round-1 `green.txt`; S0 pin: intermittent pre-fix failure in round-1 `red.txt` iter 9, 20/20 green post-fix in `fix-1.md`; reviewer read-only, evidence cited not re-run; N6 caveat recorded, suite runs non-root).
3. No existing test changed its expectation: PASS (`git diff` hunks in `emerge_getbinpkg.rs` are the two lock/create_dir_all production blocks, the helper + fallback, and two appended tests; the `let filter` move and the inline-check→`verified_final` closure refactor are behavior-identical; all five `.partial` contract tests exist exactly once each with zero diff hits).
4. No behaviour outside the entry, no unrelated hunk: PASS (production hunks lock the two writers of the same shared destination plus the read-only fallback; code-note bullets, `mod two_hosts;` wiring, and the runbook-ordered docs sentence are the only other hunks).
5. Error paths: each new `Err` or exit code has a test and a clear message that names the cause: PASS (was FAIL — F2/F3 — now closed: F2 test asserts the message starts with the uncreatable parent and never names the lockfile; lock errors format `"<lock_path>: <os error>"`; EACCES-without-final returns the original error; N7 records the accepted symmetry gap).
6. Comments and docs: no backlog numbers in `.rs`, "Portage" spelled right, the option table and `docs/` agree with the code: PASS (was FAIL — F1 — now closed: added-lines `real`-word grep rc=1 in both the diff and the untracked file; no backlog numbers/TODOs/`let _ =` in added lines; all 14 added `unwrap()` hits are inside the new `#[cfg(test)]` tests; docs sentence matches the runbook; N5 records the optional inline-cite polish).
7. Existing conventions: new functions with more than 3 parameters take an `*Args` struct; no `let _ = x;`; no new `unwrap` in production code; regexes compiled once: PASS (no new production function except the one-`&str`-arg `lock_dir_refuses_lockfile` helper; production hunks contain no `unwrap`/`let _ =`; the reused `verified_final` closure and moved `filter` binding change nothing about signatures).
8. The rule "when documentation and code disagree, follow the code" was applied and every disagreement found is listed: PASS (no doc-vs-code disagreement found; the one candidate — round-1 `research.md` cache-write description — was explicitly deferred with rationale in N2, not papered over).
9. S0 pin passes 20/20 after the fix: PASS (`fix-1.md` "Raw — S0 pin" shows 20/20 `ok. 1 passed`, 0 `FAILED`; reviewer read-only, evidence cited).
10. Five `.partial` contract tests green and unedited: PASS (each of the five names greps exactly once with zero diff hits; `fix-1.md` shows each `ok`, plus the whole `emerge_getbinpkg::tests` module `68 passed, 0 failed`).
11. Lock cannot wedge future runs: PASS (crash → kernel fd release, stale file re-lockable, unlink-on-drop + waiter retry still pinned by `portage_lock.rs::new_lockfile_holders_never_overlap` (8 threads × 200) and the reuse test's lockfile-absent assertion; the EACCES fallback takes no lock at all, so it cannot wedge one).
```

LLM/evidence/02.1022-1028/1028/review-2.md
