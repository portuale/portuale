BLOCK: 0
FIX: 3
NOTE: 4

## Findings
### F1 (FIX) New test uses the forbidden word "real"
- Where: `crates/portuale/src/remote/tests/two_hosts.rs:52`
- What is wrong: The doc comment says "Spawn one real `mrg` run", using "real" in the forbidden non-Portage sense the brief bans in all new text.
- Evidence: `grep -n "real" crates/portuale/src/remote/tests/two_hosts.rs` returns only line 52; the brief's Naming rule says never use "real"/"real Portage" and to avoid "real" in other senses in new text too.
- How to fix: Rephrase to "Spawn one `mrg` subprocess run for `host` ...".
### F2 (FIX) New lock/`create_dir_all` failure path has no pinning test
- Where: `crates/portuale/src/emerge_getbinpkg.rs:2329-2335` (and `2568-2573`)
- What is wrong: Two new fallible operations (`create_dir_all` before the lock, `acquire_new_lockfile`) surface new `Err` text with no test triggering them.
- Evidence: `git diff -U0` shows both `map_err`/`?` additions; `grep` finds no test with an unwritable/uncreatable destination; checklist item 5 requires each new `Err` to have a test.
- How to fix: Add one deterministic test (e.g. a regular file standing where the destination parent must be created, which fails even as root) asserting the error names the path.
### F3 (FIX) OWNER QUESTION is a real narrow regression: reuse now needs write permission
- Where: `crates/portuale/src/emerge_getbinpkg.rs:2573` (`fetch_remote_binpkg_for_pretend` lock-then-reuse)
- What is wrong: The pretend path previously reused a verified file with read-only access, but now takes the sibling lock first, so a read-only download dir holding a verified file errors where it used to succeed.
- Evidence: Pre-diff code had the lock-free reuse check (`target.dest.is_file()` + verify, no lock); post-diff the lock at line 2573 precedes it, and `acquire_new_lockfile` opens with `.create(true).write(true)` (`portage_lock.rs:40-47`); `download_and_verify` always wrote before so it is unaffected, and `merge_one_binary_entry`/`fetchonly` reuse without calling it, leaving the pretend path as the only regression.
- How to fix: Either fall back to lock-free verified reuse when lock acquisition fails with permission denied (safe: a read-only dir has no concurrent writer to race), or get explicit owner sign-off that write access is now required and record it in the code note.
### N1 (NOTE) Replacing the round-1 red test was legitimate — AGREE
- Where: `crates/portuale/src/remote/tests/two_hosts.rs` (second test), `green.txt` red-then-green section
- What is wrong: Nothing; this records the required judgment on swapping `each_download_of_one_destination_uses_its_own_temporary_file` for `a_second_download_reuses_the_verified_final_instead_of_refetching`.
- Evidence: Per the IMPL-B report the round-1 test was uncommitted work of this same item, never green, and its unique-temp approach was STOPped by the manager because five existing tests pin the `<file>.partial` contract; the replacement deterministically pins the new behavior (old code re-downloads unconditionally, failing with `No such file or directory` once the source is deleted, `two_hosts.rs:312` in `green.txt`).
- How to fix: No action; keep the replacement.
### N2 (NOTE) Leaving the in-place `Packages` cache write unfixed — AGREE, but record the deferral
- Where: `crates/portuale/src/emerge_getbinpkg.rs:653-657`, `research.md` §2
- What is wrong: Nothing to change now; the torn-write risk from two writers sharing one cache file is real but out of the observed-failure scope.
- Evidence: The S0 failure named only the `.partial` (`red.txt` iteration 9: `...tbz2.partial: downloaded size 18446744073709551615 != index SIZE 5131`); the current run parses the fetched text into its in-memory overlay before the best-effort write, so only a later run's parse could suffer; a rename-based atomic write touches the shared refresh path used by non-remote flows and belongs in its own slice.
- How to fix: Manager to carry the atomic-cache-write follow-up explicitly so it is not silently dropped.
### N3 (NOTE) The lock wait is unbounded and blocking — acceptable as is
- Where: `crates/portuale/src/portage_lock.rs:51` (`LOCK_EX` with no timeout)
- What is wrong: Nothing; a holder that hangs (e.g. a stalled fetch under the lock) stalls the waiter with no log line, but crash-safety and staleness are handled.
- Evidence: Crash releases the `flock` via fd close while the leftover file stays re-lockable (no stale-lock semantics); unlink-on-drop with the `nlink` guard plus waiter retry is already pinned by `new_lockfile_holders_never_overlap` (8 threads x 200); the reuse test asserts the lockfile is gone after release (`two_hosts.rs:316-321`).
- How to fix: No action; holder lifetime is bounded by fetch timeouts.
### N4 (NOTE) Backlog #1028 still reads OPEN with no observations
- Where: `LLM/backlog-tasks.md` #1028 entry vs runbook Item 2 Docs step
- What is wrong: The runbook asks to update #1028 with what was observed; the diff touches no backlog line.
- Evidence: `git diff --stat` lists only code-notes, `emerge_getbinpkg.rs`, `tests/mod.rs`, and the docs sentence; backlog entry still the OPEN residue text (likely manager-owned, given the batch edit-scope rule).
- How to fix: Manager to stamp #1028 with the S0 race evidence, the lock decision, and the F3/N2 carry-overs on close-out.

## Checklist
1. Every acceptance line has a test, and the test names which line: PASS (S0 line -> `two_remote_runs_for_two_hosts_share_one_pkgdir`, S1 line -> `a_second_download_reuses_the_verified_final_instead_of_refetching`, docs line -> `docs/portuale-agent-network.md` hunk; numbers live in the IMPL-B report since `.rs` must not carry backlog numbers).
2. Each new test fails with the fix removed: PASS (reuse test: deterministic red at `two_hosts.rs:312` pre-fix / ok post-fix in `green.txt`, because old code always re-downloaded; S0 pin: intermittent pre-fix failure in `red.txt` iter 9 with the torn-`.partial` size mismatch, 20/20 green post-fix in `green.txt`).
3. No existing test changed its expectation: PASS (`git diff` shows zero edits to existing tests; all five named `.partial` contract tests plus the 71-test `emerge_getbinpkg` module green in `green.txt`).
4. No behaviour outside the entry, no unrelated hunk: PASS (both production hunks lock the two writers of the same shared destination, which must share one lock or the race persists; plus test wiring, the runbook-ordered docs sentence, and notes).
5. Error paths have tests and messages naming the cause: FAIL (F2, F3).
6. Comments/docs discipline: FAIL (F1); otherwise clean — no backlog numbers/TODOs in new `.rs` (`grep` rc=1), Portage citations grounded (`BinpkgFetcher.py` ensure_dirs/distlock, `locks.py` `wantnewlockfile` shape, `bintree.py` cache path all verified in `3rdparty/portage`), docs sentence matches the runbook.
7. Existing conventions (`*Args`, no `let _ =`, no new prod `unwrap`, regexes): PASS (no new production function; `let _lock` is the live guard; new prod hunks contain no `unwrap` or `let _ =`; test `unwrap`s are in `cfg(test)`).
8. Doc-vs-code rule applied, disagreements listed: PASS (no disagreements found; code notes extended in the same diff as the code).
9. S0 pin passes 20/20 after the fix: PASS (`green.txt` shows two independent 20/20 batches; reviewer read-only, evidence cited not re-run).
10. Five `.partial` contract tests green and unedited: PASS (each of the five grepped test names exists exactly once and is untouched by the diff; all ok in `green.txt`).
11. Lock cannot wedge future runs: PASS (crash -> kernel fd release, stale file re-lockable, unlink-on-drop + waiter retry pinned by `portage_lock.rs` unit test and the lockfile-absent assertion).
```
