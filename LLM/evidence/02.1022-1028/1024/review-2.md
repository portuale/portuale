BLOCK: 0
FIX: 0
NOTE: 3

## Findings

### N1 (NOTE) A failing client-binary gate still has no per-check `fail` line (carried from round‑1 N5)
- Where: `crates/portuale/src/remote/plan.rs:104` (resolve) and `:552` (trial)
- What is wrong: `outcome.failures` receives the appended `bin_failures`, but `outcome.checks` does not, so a failing client-binary gate appears in the summary with no matching `mrg:   <name>: fail <detail>` line.
- Evidence: `plan.rs:104` and `:552` append to `outcome.failures` only; `outcome.checks` is untouched in that block. The item's "one line per check" now prints six static gates, not the binary gates.
- How to fix (optional, owner decision — fix-1 OWNER QUESTION 1): append one synthetic check per binary failure, or document that the binary gate reports only through the summary.

### N2 (NOTE) The documented preflight-only shape omits `--pretend`, but the predicate excludes it
- Where: `crates/portuale/src/mrg.rs:141` (help), `docs/remote-merge.md:385` (option row), `LLM/code-notes/portuale/mrg.md:54`
- What is wrong: help and docs describe the admitted shape as "(no atoms, no `--remote-binpkg`)", but `preflight_only_remote` also requires `!pretend`; a reader of the docs would expect `mrg --remote-hostname H --pretend --json` to be the preflight-only JSON run, yet it exits 2 (the F1 fix).
- Evidence: `mrg.rs:1437-1442` (predicate) vs the help excerpt and `docs/remote-merge.md:385`; the code-notes line at `mrg.md:54` says the same "(hostname, no atoms, no `--remote-binpkg`)".
- How to fix (doc-precision, one clause): add "no `--pretend`" to the parenthetical in help, the docs row, and the `mrg.md` code note.

### N3 (NOTE) "refused anywhere else" ignores the pre-existing `--status` exemption
- Where: `crates/portuale/src/mrg.rs:141` (help), `docs/remote-merge.md:385`
- What is wrong: the guard is `json && !status && !preflight_only_remote`, so `--status --json` is not refused, but the help and the docs row say "Refused … anywhere else".
- Evidence: `mrg.rs:1464-1471`; fix-1 OWNER QUESTION 2 already raises this and round‑1 checklist item 8(iii) flagged it.
- How to fix (owner decision): document the `--status` exemption in the `--json` row/help, or schedule its removal. Pre-existing, not introduced by this round.

## Round‑1 closure (verified against the current diff and by re-running)

- **B1 — CLOSED by change + evidence.** The JSON tests now drive bare `--json`: `tests/preflight.rs:543` `preflight_only_run(..., &["--json"])` and `:666` `unreachable_run(&["--json"])` — no `--status`. fix-1 §4 mutation proof reads true: removing only the `!preflight_only_remote` guard term makes both fail **by assertion** (`Some(2)` vs expected `Some(0)` / `Some(255)`, stderr `mrg: --json needs --check-world or --plan-world`), restored → 13 green. I independently ran `cargo test --release -p portuale remote::tests::preflight` → **13 passed, 0 failed**.
- **F1 — CLOSED.** `preflight_only_remote` now ends `&& !matches.get_flag("pretend")` (`mrg.rs:1441`). fix-1 §5 spot check refuses `--pretend --json` with exit 2.
- **F2 — CLOSED.** Help now names the preflight-only remote run (`mrg.rs:141`; verified via `./target/release/portuale mrg --help`). `help_is_ok` passes (re-ran: 1 passed).
- **F3 — CLOSED.** Raw top-level key order asserted on stdout bytes (`tests/preflight.rs:596-601`: `{\"host\":` first and `ok < checks < unreachable`), and `preflight_json_escapes_quotes_and_backslashes` (`:610`) proves `"`/`\` escaping via `json_string`/`json_escape`; both green. `json_escape` (`pretend/json.rs`) escapes `"` and `\`.
- **F4 — CLOSED.** `preflight_json` takes one `PreflightJsonArgs` field (`preflight.rs:421-432`); both call sites updated (`preflight.rs:493`, `plan.rs:522`); grep confirms no other caller.
- **N1 — CLOSED by docs (manager decision).** `docs/remote-merge.md:391-399` now reads "Every remote run prints one … line per gate on stdout", matching the shared `print_preflight_report` on all three paths.
- **N2 — CLOSED by docs.** `docs/remote-merge.md:406-408` states the warn-only `fail` line beside an overall ok / exit 0.
- **N3 — still valid, not a defect.** `let _ = std::fs::remove_dir_all` is test-only and matches the file's pre-existing idiom (`tests/preflight.rs:148,198,275,396,465`).
- **N4 — CLOSED.** `unreachable_run` and the real-run test now set `.env("HOME", …)` (`tests/preflight.rs:462,734`).
- **N5 — carried** to N1 above.

## Checklist

1. **PASS** — every acceptance line has a named test: per-check ok lines (a), fail + exit 1 (b), bare `--json` one object (c), unreachable 255 + json (d), plus docs; the documented invocation (`mrg --remote-hostname H --json`) is now pinned (B1), and "JSON key order + escaping" is tested (F3).
2. **PASS (reasoned; Gate M is the manager's proof)** — (a)-(d) assert on the new `checks` field / 255 arm / `preflight_json`, so removing the production change fails them; B1 §4 mutation shows the guard-term removal fails (c)/(d) by assertion.
3. **PASS** — `crates/portuale/src/remote/tests/preflight.rs` is `+354/-0` (numstat), purely additive; no pre-existing assertion touched; the (c)/(d) `--status → --json` edit sits inside the new block (manager-authorized same-item edit). pmtest tree clean at `69ac735`, the owner-authorized preflight-only `1→255` change.
4. **PASS** — no unrelated hunk; the `serde_json` dev-dependency is test support for the JSON tests; code-notes/docs document the change; F1 fixed. N1 is resolved by the broadened docs (manager decision). Residual doc-precision only (N2/N3).
5. **PASS** — 255 pinned by (d) + `real_run_against_unreachable_client_keeps_exit_1`; `Failed→1` by (b); the decision matches the `PreflightError` variant, never message text (`plan.rs:517-539`, `preflight.rs:313-320`); message names the cause (`mrg: client {host} unreachable:`).
6. **PASS (doc-precision N2/N3)** — F2 fixed (help names the preflight-only run); "Portage" correct; forbidden-pattern grep of added `.rs` lines shows no backlog numbers, no "Real Portage", no production `unwrap`/`let _` (all hits are `#[cfg(test)]`); the option table/docs match the code except the `--pretend` shape omission (N2) and the `--status` "anywhere else" (N3).
7. **PASS** — `preflight_json`→1 param (`PreflightJsonArgs`), `print_preflight_report`→1 (`PrintPreflightReportArgs`), `run_preflight_inner`→3; no new production `unwrap`/`let _`; no regex added (`OnceLock` n/a).
8. **PASS (disagreements listed)** — (i) help vs docs now agree (F2); (ii) per-check scope documented (N1); (iii) `--status` exemption vs "refused anywhere else" → N3; (iv) shape omits `--pretend` → N2. Code was followed where they diverge.

Item #1024 additions:
- "text output byte-identical for the ok and failure summary lines": **PASS** — summary literals unchanged (`preflight.rs:543` `>>> Remote preflight {}: ok`, `:546` `mrg: remote preflight {} failed:`); per-check lines are prepended; pmtest substring pins (`test_portuale.py:763,789`) still match.
- "no change to the exit code of a real install run": **PASS** — `real_run_against_unreachable_client_keeps_exit_1`; the resolve path passes `json:false` and keeps exit 1; only the preflight-only run exits 255.
- "JSON has a stable key order and escapes detail strings": **PASS** — raw top-level order asserted (`tests/preflight.rs:596-601`) and the escaping case (`:610`) round-trips `"`/`\` through `serde_json`.

Read-only evidence I ran: `cargo test --release -p portuale remote::tests::preflight` → 13 passed/0 failed; `cargo test --release -p portuale help_is_ok` → 1 passed; `cargo fmt --check` → exit 0; `python3 LLM/tools/fact_coverage.py HEAD crates/portuale/src/remote/{preflight,plan}.rs crates/portuale/src/mrg.rs crates/portuale/src/remote/tests/preflight.rs` → `0 facts not found`, exit 0; `python3 LLM/tools/code_notes_index.py` → exit 0; forbidden-pattern grep of added `.rs` lines → only `#[cfg(test)]` hits; pmtest `git status` clean.

**Spec-compliance verdict:** PASS — the entry's four behaviours (per-check lines, `--json` object, exit 0/1/255, docs) are implemented, red→green, and every round‑1 finding is closed by a change or evidence; only doc-precision NOTEs remain.

**Task-quality verdict:** APPROVED

LLM/evidence/02.1022-1028/1024/review-2.md
