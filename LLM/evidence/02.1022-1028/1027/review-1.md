BLOCK: 0
FIX: 2
NOTE: 4

## Findings
### F1 (FIX) Warn-path `pull_file` emits `remote_error` without failing the run
- Where: `crates/portuale/src/remote/stages.rs:202-210` (emission inside `pull_file`'s ssh-transport branch)
- What is wrong: on the best-effort regen/old-hook paths the caller swallows the error into a warning (`install_regenerated_env` stages.rs:375 propagates to a warn-and-continue caller; `ship_old_hook_envs` stages.rs:514/531 folds it into `warnings`), but the event has already fired, so a succeeding run can carry a `remote_error`.
- Evidence: read stages.rs:367-382 (`install_regenerated_env` returns warn-tagged `Err`), stages.rs:514-543 (`match pull_file` arms push warnings and continue), and the code-note `LLM/code-notes/portuale/remote/stages.md` which discloses it ("the event can fire without failing the run"); manager Q2 decided swallowed warnings emit no ERROR event (`green.txt:124-128`).
- How to fix: either emit only at fail-hard call sites (move the emission out of `pull_file`) or document the warn-path case in the `event.rs` schema doc, which currently says `remote_error` is "one remote failure beside its report".
### F2 (FIX) Backlog entry #1027 not updated with the decided `host_key_changed` behaviour
- Where: `LLM/backlog-tasks.md:1088` (entry #1027 text unchanged by this diff; diff adds only #1030)
- What is wrong: the runbook item-6 docs task requires updating #1027 with the `host_key_changed` decision, but the entry still says "S0 decides to parse ssh stderr or to drop that reason" while the code parses.
- Evidence: `git diff -- LLM/backlog-tasks.md` shows only the #1030 insertion; the parse decision lives only in `research.md:142-187`, `green.txt:55-63`, and code-notes.
- How to fix: append one sentence to the #1027 entry at close-out (ssh stderr parsed with plain `contains` on the two sentences; unknown failures emit `other`).
### N1 (NOTE) No `Portage file:line` citation in the new test docstrings, accepted
- Where: `crates/portuale/src/remote/tests/events.rs:333-336` and each test below (all cite "Portage has no remote mode; the oracle is the `progress` event shape plus `docs/remote-merge.md`")
- What is wrong: nothing actionable; the brief rule asks for a Portage `file:line`, which cannot exist because Portage has no remote mode.
- Evidence: the backlog entry's own oracle line says exactly that ("the existing `progress` event as the shape precedent and `docs/remote-merge.md`; Portage has no remote mode"); `research.md:142-165` documents the absence by grep over `remote/` and `crates/`.
- How to fix: no code change; this note records why the deviation stands.
### N2 (NOTE) `failed` / `other` pinned only by a manual run, `skipped` deferred to #1030
- Where: `crates/portuale/src/remote/tests/events.rs:391-437` (outcome vocabulary asserts `merged|failed|skipped:*` but only `merged` lines are observed); `LLM/evidence/02.1022-1028/1027/green.txt:94-107`
- What is wrong: nothing to fix in this diff per manager decisions Q1/Q3; `failed`+`other` were observed in a manual forged-`SIZE` run (rmkga failed, `remote_unit failed` + reason `other`, rmkgc merged), and `skipped:<reason>` never triggered because `required_by` is empty in the binary plan (filed as #1030, out of this diff).
- Evidence: `green.txt:94-107` verbatim outcome; `LLM/backlog-tasks.md` #1030 entry; `plan.rs:282-291` builds `dependents` from `entry.required_by`.
- How to fix: none here; do not re-litigate (brief direction); #1030 owns the `required_by` triage.
### N3 (NOTE) Gate M (mutation check) not yet in the evidence dir
- Where: `LLM/evidence/02.1022-1028/1027/` contains `gate.txt`, `green.txt`, `red.txt`, `research.md` only (listed 2026-12-09)
- What is wrong: nothing in the diff; checklist item 2 below passes by reasoning from `red.txt` (all 11 tests failed by assertion before the production change, `red.txt:6-17`), and the manager proves it with Gate M.
- Evidence: `red.txt:96-148` (11 failed, 0 passed, compile-error count 0); `gate.txt:5` (11 passed after).
- How to fix: manager runs Gate M per runbook §1 before the item counts as done.
### N4 (NOTE) No dedicated dead-sink remote-run test; resilience holds at the sink layer
- Where: `crates/portuale/src/progress.rs:56-61` (`emit` ignores `write_line`'s bool); `crates/portuale/src/events.rs:75-80` (same guard-then-format shape); all `remote_*` helpers return `()`
- What is wrong: nothing failing; item addition 3 passes by construction plus sink unit tests (`event.rs:848-877` stalled reader kills the sink, not the run), but no test kills the fd mid-remote-run and asserts exit 0.
- Evidence: read `progress.rs:50-61` and `EventSink::write_line` (`event.rs:119-138`); `cargo clippy` clean per `gate.txt:3`.
- How to fix: optional follow-up (close the fd reader-side mid-run, assert exit 0 and byte-identical text); not required for this item.

## Checklist
1. PASS: every acceptance line has a test naming its line (each test asserts its text control plus its event shape/reason; `failed`/`other` manual and `skipped`→#1030 are manager-accepted gaps, N2).
2. PASS: all 11 new tests failed by assertion without the production change (`red.txt:6-17`, 0 passed, no compile errors) and pass with it (`gate.txt:5`); Gate M pending (N3).
3. PASS: no existing test changed (`git diff` of test files shows only the added `mod events;` line in `remote/tests/mod.rs` plus the new file).
4. PASS: no unrelated hunk (every production hunk emits one of the four events or classifies a reason; the backlog hunk files residue #1030 as mandated).
5. PASS: no new `Err`/exit codes; every emitted reason has a test except `other`, observed in the manual failing-unit run (N2); all messages reuse the existing report text verbatim.
6. FAIL (F2): no backlog numbers in `.rs` on added lines (verified via `git diff -U0 -- '*.rs'` grep, clean), "Portage" spelled right throughout, no option changes; but the #1027 backlog entry itself is stale (F2).
7. PASS: no new function takes more than 3 parameters (`remote_preflight`/`remote_unit`/`remote_summary` take exactly 3); no added `unwrap`, `let _ =`, or regex (added-lines grep clean); existing `*Args` structs reused.
8. PASS: rule applied; disagreements found and listed: (a) code wins over stale #1027 "S0 decides" text (F2); (b) gate names use hyphens (`clock-skew`, `preflight.rs:396`) while reasons use underscores (`clock_skew`) — different fields, both match code; (c) schema doc "one remote failure beside its report" vs warn-path emission (F1); (d) `stages.rs` message rebuilt via a `let` binding is byte-identical (diff shows same `format!` string).
9. PASS: every event line is valid JSON on one line (all tests funnel lines through `parse_event_lines`, which `serde_json`-parses each line and panics otherwise, `events.rs:77-86`; `push_json_string` escapes newlines, `event.rs:380-398`).
10. PASS: reason strings are exactly the documented set (`as_str` spellings equal the `event.rs` doc list, `events.rs:289-301`; host-key sentences checked first in `classify_remote_error` `events.rs:314-316` and at the typed sites `ledger.rs:126`, `stages.rs:203`).
11. PASS: the event write failing never fails the run (return values ignored at `progress.rs:57-61` and `events.rs:75-80`; `remote_error`/`remote_fail` cannot propagate; sink-layer tests pin the deadline/dead-sink behaviour; no mid-run dead-sink test exists, N4).

LLM/evidence/02.1022-1028/1027/review-1.md
