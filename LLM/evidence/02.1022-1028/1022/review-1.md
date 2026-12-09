BLOCK: 0
FIX: 5
NOTE: 7

## Findings

### F1 (FIX) Several named value kinds / options have no refusal test
- Where: `crates/portuale-agent-proto/src/tests/mrg.rs` (whole file)
- What is wrong: the entry names "absolute path for `--remote-key-file`, `--remote-portuale-binary`, `--remote-portuale-dir` and `--remote-workdir`" and "`server:`/`client:` placement for `--remote-etc-portage` and `--remote-vdb`", and runbook T asks "one refusal test per value kind"; only the key-file abs-path, the port range, the host name and two of the three placements (etc-portage, edb) are refusal-tested. The `Choice` kind (`--remote-transport`, `--remote-strict-host-key-checking`), the `Uint` kind (`--remote-timeout`, `--remote-max-clock-skew`), the abs-path kind for `--remote-portuale-binary`/`--remote-portuale-dir`/`--remote-workdir`, the `--remote-vdb` placement, and the `REASON_MISSING_VALUE` branch are exercised only on their accept path (through `mrg_options_are_the_pinned_set`) or not at all.
- Evidence: read `tests/mrg.rs` (11 tests) — `grep` of the test bodies shows no case passing `--remote-transport bogus`, `--remote-strict-host-key-checking bogus`, `--remote-timeout x`, a relative `--remote-portuale-binary`, or `--remote-vdb=elsewhere:/x`; `validate.rs:762` (`REASON_MISSING_VALUE`) has no mrg test.
- How to fix: add refusal tests for one invalid value of each remaining kind (`Choice`, `Uint`, `AbsPath` for the three other options, `--remote-vdb` placement) and one missing-value case, each asserting the index/token/reason like the existing ones.

### F2 (FIX) The `<bin>/mrg` (one-word) program path and the foreign-mrg refusal are untested
- Where: `crates/portuale-agent/src/auth.rs:320-321` (one-word branch), `:325-326` (two-word branch)
- What is wrong: `split_program` gained two new admission branches; the only test of either is `mrg_local_transport_job_runs_to_exit_zero`, which uses a wrapper named `portuale` and therefore exercises only `<bin>/portuale mrg`. The `<bin>/mrg` branch and the refusal of a relative/foreign `mrg` path are not exercised, though the entry's S2 names "a job class for `mrg` / `portuale mrg`".
- Evidence: `grep -n mrg crates/portuale-agent/src/auth.rs crates/portuale-agent/tests/runner.rs` shows only the production branches at 320-326 and the runner test; the auth unit tests (`refuses_a_program_that_is_not_the_agent_s`, etc.) do not include `mrg`.
- How to fix: add an auth test that accepts `<bin>/mrg --getbinpkgonly …` (1 word) and refuses `mrg`, `./mrg`, `/tmp/evil/mrg` with `program not allowed` at index 0, mirroring the emerge program test.

### F3 (FIX) The new `// Portage:` line cites a portuale file, not Portage
- Where: `crates/portuale-agent-proto/src/validate.rs:553`
- What is wrong: `// Portage: mrg.rs, OPTIONS (no remote mode exists in Portage itself).` uses the `// Portage: <file>, <function>` form to cite `crates/portuale/src/mrg.rs`, which is portuale's own file. Portage has no `mrg.rs`; the comment is misleading and the file citation belongs in the code note.
- Evidence: `portuale-code-conventions/SKILL.md:57-61` and `portage-source-map/SKILL.md:64` define the form as a Portage-source reference; every other `// Portage:` in this crate cites `lib/_emerge/main.py` (`tests/validate.rs:28,52,…`).
- How to fix: delete the `// Portage:` line (or reword without the `Portage:` prefix); the `mrg.rs::OPTIONS` oracle is already recorded in `LLM/code-notes/portuale-agent-proto/validate.md`.

### F4 (FIX) New helper `check_mrg_value` takes four parameters
- Where: `crates/portuale-agent-proto/src/validate.rs:806-811`
- What is wrong: `check_mrg_value(option, value, value_at, args)` has four parameters; the batch rule is that a new multi-argument function takes an `*Args` struct (`checklist 7`).
- Evidence: read of `validate.rs:806-811`; `cargo clippy` is clean, so this is a convention, not a lint.
- How to fix: introduce a `MrgValueArgs { option, value, value_at, args }` (or reduce to three by passing the offending word instead of `args`).

### F5 (FIX) The attacker table still says the mrg surface only permits installs
- Where: `docs/portuale-agent-network.md:54` (compromised-ponte "What is left") and `:473` ("No sandbox around a job. An accepted `emerge` runs as root")
- What is wrong: after mrg, an authenticated client can also use `--remote-ssh-args`/`--remote-key-file`/`--remote-portuale-binary`. The new section at `:118-143` says so plainly, but the attacker table's "What is left" still reads "Installation, unmerge and depclean … and reading or cancelling every job; see 'Out of scope'", and the out-of-scope list (`:473`) mentions only `emerge`. The doc now contradicts itself about the extent of a compromised ponte, which is exactly the text the owner reads.
- Evidence: `docs/portuale-agent-network.md:54`, `:118-143`, `:473`; `sed`/`read` of the section.
- How to fix: add a cross-reference from row 54 (and the `:473` bullet) to "Threat model of the `mrg` class", stating that the mrg options also allow arbitrary ssh command execution / key use / file shipment.

## NOTES

### N1 (NOTE) The "complete good argv" uses an ssh-args form the real binary rejects
- Where: `crates/portuale-agent-proto/src/tests/mrg.rs:35-36`
- What is wrong: `GOOD` passes `--remote-ssh-args` as one word then `-o StrictHostKeyChecking=no` as the next. clap never swallows a flag-looking value, so `portuale mrg` rejects that shape; the `=` form is required (`mrg.rs:2215-2218`: "A value starting with `-` needs the `=` form"). The validator accepts both, so the unit test is valid, but "a complete remote run" is not a runnable job and the runner test does not exercise `--remote-ssh-args` at all.
- How to fix: use `--remote-ssh-args=-o StrictHostKeyChecking=no` in `GOOD` (or add a comment that this fixture is validator-only).

### N2 (NOTE) `is_mrg_hostname` accepts a leading `-`, which ssh reads as an option
- Where: `crates/portuale-agent-proto/src/validate.rs:835-…`; consumer `crates/portuale/src/remote/ssh.rs:103`
- What is wrong: `ssh_argv` appends `ctx.hostname` bare (no `--`), so a hostname value such as `-oProxyCommand=curl` (no space, no `@`) passes `is_mrg_hostname` and becomes an ssh option. It is not a new escalation in the shipped class, because `--remote-ssh-args` is always admitted unvalidated (same arbitrary-execution capability, owner-accepted and documented), but if an administrator narrows the mrg row to drop `--remote-ssh-args`, the hostname value is a remaining injection path.
- How to fix: reject a hostname that starts with `-` in `is_mrg_hostname` (`!value.starts_with('-')`); cheap defense in depth.

### N3 (NOTE) The two gates report the first argv word, not the offending remote option
- Where: `crates/portuale-agent-proto/src/validate.rs:772-785`; pinned at `tests/mrg.rs:448-458`
- What is wrong: the `needs --getbinpkgonly` / `needs --remote-hostname` refusals set `token = args.first()`, so a `--getbinpkgonly --remote-port 22` job names `--getbinpkgonly` rather than the `--remote-port` that needed a host name. It matches the `--pretend` gate shape, and the reason string is clear, but the runtime names the offending option (`remote/mod.rs:296`).
- How to fix: optionally report the first `other_remote` option's index/token; otherwise keep the pinned shape.

### N4 (NOTE) `--getbinpkgonly` required blocks a getbinpkgonly-less preflight through the agent
- Where: `crates/portuale-agent-proto/src/validate.rs:772-778`
- What is wrong: a preflight-only run `mrg --remote-hostname H` (no atoms, no `--remote-binpkg`) has no `--getbinpkgonly`, so the class refuses it. This is per the owner decision, but it interacts with ponte's preflight (#1024)/`--remote-list-installed` (#1025).
- How to fix: confirm no ponte flow needs a getbinpkgonly-less job submitted to the agent; if it does, resolve in #1025's scope, not here.

### N5 (NOTE) Two minor staleness points in the code note / index
- Where: `LLM/code-notes/portuale-agent-proto/validate.md` (new `## JobClass::Mrg` bullet) and `LLM/code-notes/INDEX.md:616`
- What is wrong: the bullet attaches `mod.rs:366-374` to the whole abs-path group, but that range only checks `--remote-portuale-dir` (key-file/binary are non-empty-only there); the INDEX summary still says the module covers an `emerge` argv though it now also validates mrg.
- How to fix: cite `mod.rs:366-370` for `--remote-portuale-dir` only and `remote_workdir` as the entry's stricter rule; optionally refresh the summary line.

### N6 (NOTE) `docs/remote-merge.md` still advertises two options that do not exist
- Where: `docs/remote-merge.md:285,368,376` (`--remote-keep-workdir`, `--remote-jobs`)
- What is wrong: research §6.1 found these stale rows; the diff correctly does not admit them and the pinned test refuses them, but the doc is unchanged so the doc/code disagreement remains in the tree. Out of #1022's file scope.
- How to fix: file/keep as a separate docs fix; do not admit the phantoms.

### N7 (NOTE) The two green.txt OWNER QUESTIONs, judged
- allowlist_file.rs needed no change: **confirmed.** `split_rule` handles a single-word `mrg` (`allowlist_file.rs:150-162`), `rule_options("mrg")` returns the 22 longs (`validate.rs:182`), and `keeps_option` enforces the narrowed row (`allowlist_file.rs:49-55`). No edit is wanted.
- The threat-model wording stands, subject to F5 (cross-reference the table).

## Checklist

1. Every acceptance line of the backlog entry has a test, and the test names which line — **FAIL (F1, F2)**. mrg class/pin, getbinpkgonly, user_extra, host name, port and two placements are covered; the `<bin>/mrg` form, abs-path for `--remote-portuale-binary`/`--remote-portuale-dir`/`--remote-workdir`, and the `--remote-vdb` placement are not.
2. Each new test fails when the production change is removed — **PASS**. `red.txt` shows 11 proto + 1 runner test failing by assertion (`program not allowed`); I re-ran `cargo test -p portuale-agent-proto mrg` and got 11 passed with the change (`/tmp` run above).
3. No existing test changed its expectation — **PASS**. `git diff --numstat`: `tests/mod.rs` +1/0, `runner.rs` +112/0; the only deletions in `validate.rs` are the two match arms that gained `Mrg`.
4. No behaviour outside the entry changed: no unrelated hunk — **PASS**. Diff hunks are the `mrg` class, `split_program`, docs section, notes and tests only.
5. Error paths: each new `Err` has a test and a clear message — **FAIL (F1)**. `REASON_MISSING_VALUE` and the `Choice`/`Uint`/remaining `AbsPath`/`--remote-vdb` refusals are untested; reasons otherwise name the cause.
6. Comments and docs: no backlog numbers in `.rs`, "Portage" spelled right, table and docs agree — **FAIL (F3, F5)**. No `#NNN` in `.rs`; the `// Portage: mrg.rs` citation is wrong; the attacker table understates the mrg surface.
7. Existing conventions: `*Args` for >3 params, no `let _ =`, no new production `unwrap`, regexes once — **FAIL (F4)**. `check_mrg_value` takes 4 params; no new `unwrap`/`let _`/regex in production (the runner test's `unwrap`s are test code).
8. "Documentation disagrees → follow code", every disagreement listed — **PASS** with N6 (remote-merge phantoms still present, correctly not admitted) and N8 below (backlog literal "options of the mrg.rs table" narrowed by the owner to `remote_*` + `--getbinpkgonly`; code follows the owner decision).

Item additions:
- "No word reaches `Command::new` without being in the table" — **PASS**. `validate_mrg` checks every word (positionals via `check_positional`, options via the table); `server.rs:772` validates before `runner.submit`; `add_default_options` is a no-op for mrg (`options.rs:41-51`).
- "The refusal messages name the word and the reason like `emerge`" — **PASS** (reasons equal emerge's; see N3 on the gate token).
- "The pinned set test lists every long name" — **PASS**. `PINNED` is 22 entries, exactly `MRG_OPTIONS` order and exactly the 21 `mrg.rs` `remote_*` longs (script-verified `order match: True`, `PINNED match: True`); phantoms `--remote-keep-workdir`/`--remote-jobs` are refused.
- "No new `JobClass` arm is a `_ =>` catch-all" — **PASS**. `rule_name` has an explicit `Mrg` arm; `class_actions`/`check_positional` bind `Mrg` into explicit `|` arms; no `_ =>` added.

Extra checks the brief asked for: (a) table vs the 21-row research table — every `remote_*` present, phantoms absent, `--vdb-*`/`--future-options` refused "not allowed" when agent-typed and "changes the command" when user-typed — **PASS** (test 7 vs test 9 pin both). (b) `JobClass::Mrg` arms complete, no catch-all; emerge/sestante arms untouched — **PASS**. (c) `split_program` admits only `<bin>/mrg` and `<bin>/portuale mrg`; no relative/foreign path — **PASS in code, F2 on test coverage**. (d) Q2 abs-path set exactly `--remote-key-file`, `--remote-portuale-binary`, `--remote-portuale-dir`, `--remote-workdir`, placements for etc/vdb, edb server-only — **PASS** (`validate.rs:596-700`). (e) Q3 hostname-required gate — **PASS** (test 11). (f) `--remote-ssh-args` free text to ssh — **PASS**, the section says plainly it lets a client run any command through ssh (`docs/portuale-agent-network.md:126-131`). (g) `user_extra` shift for 1- vs 2-word programs — **PASS by reading** `auth.rs:250-258` (`checked_sub(program_words)`); untested for mrg specifically (folded into F2/N3). (h) `rule_options`/`RULES`/`allowlist_file` lets an admin narrow the row — **PASS**, verified no edit needed (N7). (i) the allowlist-file closed-row shape still holds — **PASS** (`split_rule` refuses an option not in `rule_options("mrg")`).

## Verdict

The change is functionally correct and deny-by-default for the admitted set, the tables and kinds match `mrg.rs::OPTIONS`/`remote::check_remote` exactly, and the threat-model text is honest about the three admitted risky options (the ssh-args capability subsumes the lesser server-side read/write surfaces like `server:` placements and `--remote-ledger-dir`, which is why they need no separate paragraph). The findings are missing refusal tests for several named kinds/options (F1), an untested one-word `mrg` program branch (F2), one wrong `Portage:` citation (F3), an `*Args` convention slip (F4), and an attacker-table paragraph that now understates the mrg surface (F5). No BLOCK-level defect was found; `cargo fmt --check`, `cargo clippy --release --all-targets -p portuale-agent-proto -p portuale-agent`, and `cargo test --release -p portuale-agent-proto mrg` all pass on this tree, matching `gate.txt`.

LLM/evidence/02.1022-1028/1022/review-1.md
