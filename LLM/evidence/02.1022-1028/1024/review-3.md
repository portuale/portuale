BLOCK: 0
FIX: 0
NOTE: 1

## Findings

### N1 (round‑2 N1) — CLOSED. Binary‑gate failures are documented as summary‑only, accurately, and directly beside the per‑gate scope sentence.
- **Where:** `docs/remote-merge.md:398`.
- **What is now right:** The new sentence "A failing client-binary gate reports only through the failure summary, with no matching per-gate `fail` line." sits immediately after the per‑gate scope sentence ("Every remote run prints one … line per gate on stdout … before the final summary", `docs/remote-merge.md:395-398`). It is accurate: `plan.rs:101-103` (resolve) and `:550-552` (trial) append `bin_failures` into `outcome.failures` only, leaving `outcome.checks` untouched; `print_preflight_report` emits per‑check lines solely from `checks` (`preflight.rs:521-528`) and the failure summary solely from `failures` (`preflight.rs:546-549`). A failing client‑binary gate therefore appears in the summary with no matching per‑check line, exactly as the docs now state — no synthetic checks were added (manager decision).
- **Evidence:** read `plan.rs:88-132` and `preflight.rs:475-552`; `grep` confirms `outcome.failures.append(&mut bin_failures)` at `plan.rs:103` and `:552` with no `outcome.checks` push in either binary‑gate block.

### N2 (round‑2 N2) — CLOSED. All three places now say the preflight‑only shape excludes `--pretend`.
- **Where:** `crates/portuale/src/mrg.rs:141` (help), `docs/remote-merge.md:385` (option row), `LLM/code-notes/portuale/mrg.md:54` (code note).
- **What is now right:** the help string reads "… (no atoms, no --remote-binpkg, no --pretend) …" (live `./target/release/portuale mrg --help`, captured below); the docs row reads "(no atoms, no `--remote-binpkg`, no `--pretend`)"; the code note reads "(hostname, no atoms, no `--remote-binpkg`, no `--pretend`)". All three match the predicate at `mrg.rs:1437-1442`, whose last term is `&& !matches.get_flag("pretend")` (`:1441`). `help_is_ok` is green.
- **Evidence:** the three reads plus live help output.

### N3 (round‑2 N3) — CLOSED for the asked docs row; one residual optional help‑string NOTE.
- **Where:** `docs/remote-merge.md:385` (docs row), `crates/portuale/src/mrg.rs:141` (help), guard `crates/portuale/src/mrg.rs:1464-1467`.
- **What is now right (the asked item):** the `--json` docs row now ends "Refused without `--check-world`/`--plan-world` anywhere else except with `--status`.", documenting the pre‑existing `--status` exemption, and the guard `matches.get_flag("json") && !matches.get_flag("status") && !preflight_only_remote(&matches)` (`mrg.rs:1464-1467`) is unchanged exactly as ordered. The code note already documents the same exemption (`mrg.md:58`).
- **Residual NOTE (optional, pre‑existing):** the help string still ends "refused anywhere else" with no `--status` qualifier, so help and the now‑precise docs row disagree on the `--status` edge (`mrg --status --json` is admitted by the guard, but the help implies refusal). This is the help half of round‑2 N3; fix‑2 deliberately scoped `mrg.rs` to N2‑only. It is listed here per checklist item 8, is not introduced by this round, and needs no action unless the owner wants help and docs to match.
- **Evidence:** `grep 'except with .--status' docs/remote-merge.md` → `:385`; live help (below) shows "refused anywhere else"; guard read at `mrg.rs:1464-1467`.

### Scope confirmation (nothing else changed since round 2)
- Current diff file list is the same ten files as `review-2.md`'s scope (`Cargo.lock`, `crates/portuale/Cargo.toml`, `mrg.rs`, `remote/{plan,preflight}.rs`, `remote/tests/preflight.rs`, three `LLM/code-notes/…`, `docs/remote-merge.md`), plus the expected untracked `LLM/evidence/02.1022-1028/1024/`.
- `remote/tests/preflight.rs` is still `+354/-0` (numstat) — no pre‑existing expectation touched.
- pmtest is clean at `69ac735` ("Remote preflight: unreachable client exits 255, not 1 (#1024)"), same as round 2.
- fix‑2's claim holds: the only content added this round is the help string, the docs row + Preflight‑report sentence, and the `mrg.md:54` line — docs/help only, no production or test code.

## Checklist

1. **PASS (carried from review‑2 item 1, unchanged this round)** — every acceptance line keeps its named test (per‑check ok lines, fail + exit 1, bare `--json` one object, unreachable 255 + json, docs); the documented invocation and JSON key order + escaping are already pinned. This round is docs/help only.
2. **PASS (carried from review‑2 item 2, unchanged)** — the production change is untouched by fix‑2 (no code hunk this round); review‑2's B1 mutation proof stands (removing the `!preflight_only_remote` guard term fails the `--json` tests by assertion), Gate M is the manager's proof.
3. **PASS (carried from review‑2 item 3, re‑confirmed by numstat)** — `remote/tests/preflight.rs` remains `+354/-0`; no existing test expectation changed.
4. **PASS** — the round's hunks are exactly the three doc/help edits answering N1/N2/N3; no unrelated hunk. The production hunks are the already‑reviewed rounds‑1/2 work.
5. **PASS (carried from review‑2 item 5, unchanged)** — exit codes 0/1/255 and the `Failed→1` real‑run path are untouched this round; messages name the cause.
6. **PASS (re‑verified this round)** — no backlog number in `.rs`, "Portage" correct, and the option table/help now agree with the code on the preflight‑only shape (N2) and the `--status` exemption (N3‑docs); the residual help "anywhere else" wording is logged under item 8. No production `unwrap`/`let _` in added code.
7. **PASS (carried from review‑2 item 7, unchanged)** — `preflight_json`/`print_preflight_report` use single `*Args` structs, no new production `unwrap`/`let _`, no regex added (`OnceLock` n/a); this round adds no code.
8. **PASS (disagreements listed)** — N1 accurate (no disagreement); N2 all three agree; N3 docs row + code note agree with the guard, with the single remaining help‑vs‑guard disagreement ("refused anywhere else") recorded as the residual NOTE above.

Item #1024 additions (all carried from review‑2; no code touched this round):
- "text output byte‑identical for the ok and failure summary lines": **PASS (carried)** — summary literals unchanged (`preflight.rs:543`, `:546`); per‑check lines prepended.
- "no change to the exit code of a real install run": **PASS (carried)** — `real_run_against_unreachable_client_keeps_exit_1`; only the preflight‑only run exits 255.
- "JSON has a stable key order and escapes detail strings": **PASS (carried)** — raw top‑level order asserted (`tests/preflight.rs:596-601`) and the `"`/`\` escaping case (`:610`); confirmed still green in the run below.

Read‑only evidence I ran (this session):
- `cargo test --release -p portuale remote::tests::preflight` → **13 passed, 0 failed**, exit 0.
- `cargo test --release -p portuale help_is_ok` → **1 passed, 0 failed**, exit 0.
- `cargo fmt --check` → exit 0.
- `./target/release/portuale mrg --help | grep -A3 -- '--json'` → "… (no atoms, no --remote-binpkg, no --pretend): the preflight report as one JSON object; refused anywhere else".
- `git diff --numstat` / `git status --short` (portuale) and `git status --short` (pmtest) → file list as above; pmtest clean at `69ac735`.

**Spec‑compliance verdict:** PASS — the three carried NOTEs are resolved as asked (N1 accurate and adjacent, N2 in all three places, N3 docs row plus unchanged guard); only one optional pre‑existing help‑wording NOTE remains.

**Task‑quality verdict:** APPROVED

LLM/evidence/02.1022-1028/1024/review-3.md
