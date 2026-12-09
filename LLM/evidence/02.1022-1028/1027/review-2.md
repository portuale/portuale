BLOCK: 0
FIX: 1
NOTE: 4

## Findings
### F2 (FIX) Backlog entry #1027 not updated with the decided `host_key_changed` behaviour (manager-owned, no worker code)
- Where: `LLM/backlog-tasks.md:1088` (entry #1027 text unchanged; this diff's only backlog hunk adds #1030)
- What is wrong: the runbook item-6 docs task requires updating #1027 with the `host_key_changed` decision, but the entry still says "S0 decides to parse ssh stderr or to drop that reason" while the code parses.
- Evidence: `git diff HEAD --stat` shows the sole backlog hunk is `+2` lines for #1030; `sed -n 1088p LLM/backlog-tasks.md` still reads the S0-decides sentence; the parse decision lives only in `research.md`, `green.txt:55-63`, and code notes.
- How to fix: manager appends one sentence to the #1027 entry at close-out (ssh stderr parsed with plain `contains` on the two sentences; unknown failures emit `other`).
### N1 (NOTE) No `Portage file:line` citation in the new test docstrings, accepted
- Where: `crates/portuale/src/remote/tests/events.rs:993-994` (and every test above, all citing "Portage has no remote mode; the oracle is the `progress` event shape plus `docs/remote-merge.md`")
- What is wrong: nothing actionable; the brief rule asks for a Portage `file:line`, which cannot exist because Portage has no remote mode.
- Evidence: the backlog entry's own oracle line says exactly that ("the existing `progress` event as the shape precedent and `docs/remote-merge.md`; Portage has no remote mode"); `research.md` documents the absence by grep over `remote/` and `crates/`.
- How to fix: no code change; this note records why the deviation stands.
### N2 (NOTE) `failed` / `other` pinned only by a manual run, `skipped` deferred to #1030
- Where: `crates/portuale/src/remote/tests/events.rs:425-428` (outcome vocabulary asserts `merged|failed|skipped:*` but only `merged` lines are observed); `LLM/evidence/02.1022-1028/1027/green.txt` failing-unit attempt
- What is wrong: nothing to fix in this diff per manager decisions Q1/Q3; `failed`+`other` were observed in a manual forged-`SIZE` run (rmkga failed, `remote_unit failed` + reason `other`, rmkgc merged), and `skipped:<reason>` never triggered because `required_by` is empty in the binary plan (filed as #1030, out of this diff).
- Evidence: `green.txt` failing-unit outcome verbatim; `LLM/backlog-tasks.md` #1030 entry; `plan.rs` dependents built from `entry.required_by`.
- How to fix: none here; #1030 owns the `required_by` triage.
### N3 (NOTE) Gate M (mutation check) not yet in the evidence dir
- Where: `LLM/evidence/02.1022-1028/1027/` contains `fix-1.md`, `gate.txt` (now with a round-2 section), `green.txt`, `red.txt`, `research.md`, `review-1.md` only (listed 2026-12-09, no `mutation.txt`)
- What is wrong: nothing in the diff; checklist item 2 below passes by reasoning from `red.txt` (all 11 phase-T tests failed by assertion before the production change) plus fix-1 §3 (the new warn-path test FAILED by assertion on the round-1 tree with the quoted `remote_error` line, then went green after the one-block fix), and the manager proves it with Gate M.
- Evidence: `red.txt` (11 failed, 0 passed, compile-error count 0); `fix-1.md §3` red quote vs `§8` 12/12 green; `gate.txt` round-2 section (12 events tests, 108 remote suite, workspace 1601 passed / 2 baseline-only failures).
- How to fix: manager runs Gate M per runbook §1 before the item counts as done.
### N4 (NOTE) No dedicated dead-sink remote-run test; resilience holds at the sink layer
- Where: `crates/portuale/src/progress.rs` emit guard, `crates/portuale/src/events.rs` guard-then-format shape, all `remote_*` helpers returning `()`
- What is wrong: nothing failing; item addition 3 passes by construction plus sink unit tests (stalled reader kills the sink, not the run), but no test kills the fd mid-remote-run and asserts exit 0.
- Evidence: read the emit guards; `cargo clippy` clean per `gate.txt` round 2; `remote_error`/`remote_fail` cannot propagate.
- How to fix: optional follow-up (close the fd reader-side mid-run, assert exit 0 and byte-identical text); not required for this item.

## Checklist
1. PASS: every acceptance line has a test naming its line (each test asserts its text control plus its event shape/reason; `failed`/`other` manual and `skipped`→#1030 are manager-accepted gaps, N2).
2. PASS: all 11 phase-T tests failed by assertion without the production change (`red.txt`, 0 passed, no compile errors) and pass with it (`gate.txt` round 1); the new warn-path test failed by assertion on the round-1 tree (`fix-1.md §3`, quoted `remote_error` with reason `unreachable`) and passes after the fix (`fix-1.md §8`, 12/12; `gate.txt` round 2); Gate M pending (N3).
3. PASS: no existing test changed its expectation (tracked test-file diff is only the added `mod events;` line in `remote/tests/mod.rs` plus the new untracked test file; the fix round touched one existing test file only by appending one test plus one helper, `fix-1.md §11`).
4. PASS: no behaviour outside the entry changed (every production hunk emits one of the four events or classifies a reason; the backlog hunk files residue #1030 as mandated; the fix round's only production hunk is the 5-line comment replacing the removed emission in `stages.rs:203-207`).
5. PASS: no new `Err`/exit codes; every emitted reason has a test except `other`, observed in the manual failing-unit run (N2); warn-path pulls now emit nothing and all messages reuse the existing report text verbatim (fail-hard `pull_file`-adjacent pins `remote_error_unreachable…` / `remote_error_host_key_changed…` still green, `fix-1.md §8`).
6. FAIL (F2): no backlog numbers in `.rs` on added lines (added-lines grep clean, exit 1 = no hits), "Portage" spelled right throughout (`events.rs` docstrings), no option changes; but the #1027 backlog entry itself is still stale (F2, manager-owned at close-out).
7. PASS: no new function takes more than 3 parameters (`remote_preflight`/`remote_unit`/`remote_summary` take exactly 3); no added `unwrap`, `let _ =`, or regex (added-lines grep clean); the new `drain_available` helper uses raw `libc` calls with explicit error handling, matching the file's existing helpers; existing `*Args` structs reused.
8. PASS: rule applied; disagreements found and listed: (a) code wins over stale #1027 "S0 decides" text (F2); (b) gate names use hyphens (`clock-skew`) while reasons use underscores (`clock_skew`) — different fields, both match code; (c) schema doc "one remote failure beside its report" now matches the code after F1 (warn paths emit nothing, fail-hard sites emit with the typed classification); (d) the `stages.rs` message rebuild is still byte-identical after the move — the round-2 production diff is only the 5-line comment, the `format!` shape untouched.
9. PASS: every event line is valid JSON on one line (all tests funnel lines through `parse_event_lines`, which `serde_json`-parses each line and panics otherwise, `events.rs:77-86`; `push_json_string` escapes newlines).
10. PASS: reason strings are exactly the documented set (`as_str` spellings equal the `event.rs` doc list, `events.rs:289-301`, incl. the new test's `Unreachable` assertion at `events.rs:1027-1032`); host-key sentences checked first in `classify_remote_error` (`events.rs`) and at the typed sites (`ledger.rs:126-135`).
11. PASS: the event write failing never fails the run (return values ignored at the emit guards; `remote_error`/`remote_fail` cannot propagate; sink-layer tests pin the deadline/dead-sink behaviour; no mid-run dead-sink test exists, N4).

LLM/evidence/02.1022-1028/1027/review-2.md
