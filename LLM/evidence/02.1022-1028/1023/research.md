# Item 1 #1023 Phase R — research

> Saved verbatim by the manager from the REV-A worker log
> (`.superpowers/sdd/ponte/p1023-r1.log`, lines 151-316): the REV-A agent is
> read-only and could not write this file itself. Branch verified:
> `backlog/1022-1028-ponte`, `date +%F` → `2026-12-08`.

## Q1 — Every place where the number 10 is the ledger size

Command required by the brief (plus the two follow-ups the brief names):

```
grep -rn 'tail -n 10\|> 10\|last 10\|last ten\|keep' crates/portuale/src/remote/ docs/remote-merge.md docs/remote_emerge_examples.md
```

Ran as (in `/home/vivo/repo/PORTUALE/portuale`):

```
grep -rn 'tail -n 10\|> 10\|last 10\|last ten\|keep' crates/portuale/src/remote/ docs/remote-merge.md docs/remote_emerge_examples.md 2>&1 | head -n 100
```

Trimmed relevant output (full run returns ~50 lines; only the ledger-size
hits plus the confusable `10`s are listed here; all `keep`/`keep-going`/
`TempDir::keep()` hits are non-ledger and classified below):

```
crates/portuale/src/remote/ledger.rs:20:/// Append one line, keeping the last 10 (rotation both sides share).
crates/portuale/src/remote/ledger.rs:29:    while lines.len() > 10 {
crates/portuale/src/remote/ledger.rs:57:/// `<pkgdir>/remote-ledger/<hostname>`, last 10 kept. Takes the ledger
crates/portuale/src/remote/ledger.rs:83:/// `<base>/<hostname>` (last 10 kept). `None` when absent/empty.
crates/portuale/src/remote/merge_flow.sh:212:    tail -n 10 "$LEDGER_FILE" > "$LEDGER_FILE.tmp" 2>/dev/null && mv "$LEDGER_FILE.tmp" "$LEDGER_FILE" 2>/dev/null || warn ledger "rotate $LEDGER_FILE"
docs/remote-merge.md:299:  appended to a ledger; each side keeps the **last 10** ledger entries
crates/portuale/src/remote/mod.rs:314:        None => 10,
docs/remote-emerge_examples.md: No `tail -n 10` / `last 10` hit (only `tail -3` inspection, see below).
```

Additional exact checks ran:

```
ls docs/remote_emerge_examples.md
grep -rn 'ledger\|LEDGER' docs/remote_emerge_examples.md
grep -rn 'tail -n' crates/portuale/src/remote/
grep -rn 'LEDGER_KEEP' crates/ docs/
grep -rn 'last 10\|last ten' crates/ docs/
```

Outputs (trimmed):

```
docs/remote_emerge_examples.md  (exists)
docs/remote_emerge_examples.md:191:podman exec server bash -c 'tail -3 /var/cache/binpkgs/remote-ledger/* 2>/dev/null'  # server ledger
crates/portuale/src/remote/merge_flow.sh:212:    tail -n 10 "$LEDGER_FILE" ...
crates/portuale/src/remote/ledger.rs:109:        "f={};\nif [ -f \"$f\" ]; then tail -n 1 \"$f\"; fi\n",
grep LEDGER_KEEP → no output (exit 1): no constant exists yet
grep 'last 10|last ten' →
  crates/portuale/src/remote/ledger.rs:20,57,83 + docs/remote-merge.md:299
  (plus runbook/backlog prose, not code)
```

Classification:

- Ledger size (must change to 50): 6 code/doc places.
  - `crates/portuale/src/remote/ledger.rs:20` — doc comment on `ledger_append`.
  - `crates/portuale/src/remote/ledger.rs:29` — `while lines.len() > 10`, the only Rust rotation.
  - `crates/portuale/src/remote/ledger.rs:57` — doc on `record_server_ledger`.
  - `crates/portuale/src/remote/ledger.rs:83` — doc on `server_latest_ledger`.
  - `crates/portuale/src/remote/ledger.rs:73` — `/// The newest (last non-empty) line of a last-10 ledger file.` — fourth “last 10” doc the runbook counts (hyphenated `last-10`, missed by the `last 10` grep but hit by `last ten`/`keep` triage; confirmed by read).
  - `crates/portuale/src/remote/merge_flow.sh:212` — `tail -n 10 "$LEDGER_FILE"`, the client-side rotation the entry originally missed.
  - `docs/remote-merge.md:299` — `each side keeps the **last 10** ledger entries`.
- Not ledger size (must not change):
  - `crates/portuale/src/remote/mod.rs:314` — `None => 10` is the `--remote-timeout` default (10 s connect timeout). Nearby `mod.rs:320` `None => 900` is `--remote-max-clock-skew`. Confusable numbers, unrelated to ledger.
  - `crates/portuale/src/remote/ledger.rs:109` — `tail -n 1` in `read_client_latest_ledger`: reads only the newest line for the strict gate, not a rotation size. Unaffected by 10→50.
  - `docs/remote_emerge_examples.md:191` — `tail -3 ... remote-ledger/*`: a manual inspection example (show last 3 lines), not rotation logic.
  - Every other `keep` hit from the required grep (`keep-going`, `TempDir::keep()`, `keeps … LC_ALL`, `keep their own xpak`, `keeps the build-time env`, `keep failed workdirs`, etc. in `plan.rs:163,183,309,372`, `stages.rs:327,381,385`, `binpkg_flow.rs:136,211,381`, `tests/*`, `docs/remote-merge.md:148,185,281-282,285,368,411,521,524,529,540,555,566`) is prose or unrelated retention, not the ledger size.
- No third rotation place found: `grep -rn 'LEDGER_KEEP' crates/ docs/` is empty; `grep -rn 'tail -n' crates/portuale/src/remote/` returns only `merge_flow.sh:212` (`tail -n 10` rotation) and `ledger.rs:109` (`tail -n 1` newest-line read). No `tail -n 50`, no env var, no other `> 10` / `last ten` in code.

## Q2 — Where `ledger_append` is called and where the shell rotation runs

Commands:

```
grep -rn 'ledger_append' crates/
grep -rn 'LEDGER_FILE\|LEDGER_LINE\|MERGE_LEDGER' crates/portuale/src/remote/  (triage)
read crates/portuale/src/remote/ledger.rs, plan.rs, merge_script.rs, merge_flow.sh
```

Output (trimmed):

```
crates/portuale/src/remote/ledger.rs:21:pub(crate) fn ledger_append(path: &std::path::Path, line: &str) -> Result<(), String> {
crates/portuale/src/remote/ledger.rs:64:    ledger_append(&ledger_dir.join(sanitize_hostname(hostname)), &entry.line())
crates/portuale/src/remote/tests/ledger.rs:4:fn ledger_append_keeps_the_last_ten_lines() {
crates/portuale/src/remote/tests/ledger.rs:8:        ledger_append(&path, &format!("line{n}")).unwrap();
```

Answers with `file:line`:

- Definition: `crates/portuale/src/remote/ledger.rs:21-30` (`ledger_append`; rotation at `:29` `while lines.len() > 10`).
- Only non-test caller: `crates/portuale/src/remote/ledger.rs:59-65` (`record_server_ledger` at `:59`, call at `:64` `ledger_append(&ledger_dir.join(sanitize_hostname(hostname)), …)`).
- `record_server_ledger` caller (server side per merged entry): `crates/portuale/src/remote/plan.rs:468` inside `run_one_remote_unit` (`:373-469`); ledger entry built at `plan.rs:446-451`, client spec at `plan.rs:452-455`, client merge at `plan.rs:456-467`, server record at `plan.rs:468` `record_server_ledger(server_ledger_base, &ctx.hostname, &ledger_entry)?`. Server base resolved at `plan.rs:210-213` (`--remote-ledger-dir` or `<PKGDIR>/remote-ledger`).
- Shell (client) rotation: `crates/portuale/src/remote/merge_flow.sh:209-216` (guard at `:209` `if [ -n "$LEDGER_FILE" ]`, append at `:211`, rotate at `:212` `tail -n 10 …`, trailer at `:213` `MERGE_LEDGER=ok` / `:215` warn / `:218` `skip:none-requested`).
- Wiring proving both sides are covered: `crates/portuale/src/remote/merge_script.rs:407` (`MERGE_FLOW` is `include_str!("merge_flow.sh")`), `merge_script.rs:411-418` (`LedgerSpec { file, line }`), `merge_script.rs:429` (`ledger` arg), `merge_script.rs:474-475` (`LEDGER_FILE=` / `LEDGER_LINE=` header), `merge_script.rs:501-502` (quoting of `ledger.file`/`ledger.line`), `merge_script.rs:503-504` (`{helpers}{flow}` concatenation); `plan.rs:452-460` builds the `LedgerSpec` from `client_ledger_file(ctx)` (`ledger.rs:69-71`) and passes it to `run_binpkg_flow`. So Rust `ledger_append` = server file, shell `tail` = client file.

No `graft` binary was invoked; the brief allows `grep -n` as the alternative and it suffices here (two call sites total: one production, one test file).

## Q3 — Which existing tests assert 10

Commands:

```
grep -rn 'tail -n\|LEDGER\|ledger' crates/portuale/src/remote/tests/
grep -rn 'tail -n 10\|tail -n 50\|MERGE_LEDGER\|LEDGER_FILE\|LEDGER_LINE' crates/portuale/src/remote/tests/
read crates/portuale/src/remote/tests/ledger.rs, tests/merge_script.rs
```

Outputs:

```
crates/portuale/src/remote/tests/ledger.rs:4:fn ledger_append_keeps_the_last_ten_lines() {
crates/portuale/src/remote/tests/ledger.rs:8:        ledger_append(&path, &format!("line{n}")).unwrap();
crates/portuale/src/remote/tests/ledger.rs:22:fn newest_ledger_line_reads_the_last_non_empty_line() {
... (ledger_lines_match test, no size assertion)
crates/portuale/src/remote/tests/merge_script.rs:37:        ledger: None,
second grep (tail/MERGE_LEDGER/LEDGER_FILE in tests/) → no output
```

Answers:

- Asserts 10 (must be updated by phase T/C, not edited here): `crates/portuale/src/remote/tests/ledger.rs:4-18` (`ledger_append_keeps_the_last_ten_lines`; appends 14 lines at `:7-9`, asserts `kept.len() == 10` at `:15`, `kept[0] == "line4"` at `:16`, `kept[9] == "line13"` at `:17`). This is the only size assertion.
- Does not assert a size (must stay untouched):
  - `crates/portuale/src/remote/tests/ledger.rs:22-30` (`newest_ledger_line_reads_the_last_non_empty_line`): the string `"10 old 0 pkg\n…"` at `:26` is arbitrary test data (a timestamp), not a size pin.
  - `crates/portuale/src/remote/tests/ledger.rs:33-42` (`ledger_lines_match_requires_byte_identical_newest_lines`): equality semantics only.
  - `crates/portuale/src/remote/tests/merge_script.rs`: no `tail -n`, no `LEDGER_FILE`, no `MERGE_LEDGER` assertion today (only `ledger: None` at `:37` in the `generated_scripts_use_absolute_portuale_bin` fixture). Confirmed by the empty second grep. Phase T must add the new `tail -n 50` script-text test; there is nothing to rename there.
- No other test greps the script text for the rotation: `grep -rn 'tail -n' crates/portuale/src/remote/tests/` is empty; `MERGE_FLOW` is only order-checked in `tests/merge_script.rs:331-362` (`merge_flow_applies_chown_before_chmod`), unrelated.

## Q4 — Whether `--remote-require-ledger-match` reads the newest line only (unaffected)

Commands:

```
grep -rn 'require_ledger_match\|require-ledger-match\|check_ledger_match\|newest_ledger_line\|server_latest_ledger\|ledger_lines_match' crates/portuale/src/
read crates/portuale/src/remote/ledger.rs:73-160, plan.rs:214-217
```

Relevant output already quoted; key lines:

```
crates/portuale/src/mrg.rs:1073:        id: "remote_require_ledger_match",
crates/portuale/src/mrg.rs:1074:        long: "--remote-require-ledger-match",
crates/portuale/src/remote/mod.rs:196-199: Strict-mode ... newest ledger line agree.
crates/portuale/src/remote/mod.rs:272:    "remote_require_ledger_match",
crates/portuale/src/remote/mod.rs:396:        require_ledger_match: matches.get_flag("remote_require_ledger_match"),
crates/portuale/src/mrg.rs:2377-2379,2410:        let m = parse(&["--remote-hostname", "h", "--remote-require-ledger-match"]).unwrap();
crates/portuale/src/mrg.rs:2379:        assert!(ctx.require_ledger_match);
crates/portuale/src/remote/plan.rs:216-217: if ctx.require_ledger_match { check_ledger_match(...) }
crates/portuale/src/remote/ledger.rs:73-80: newest_ledger_line (rfind last non-empty)
crates/portuale/src/remote/ledger.rs:84-88: server_latest_ledger → newest_ledger_line
crates/portuale/src/remote/ledger.rs:100-138: read_client_latest_ledger → tail -n 1 + newest_ledger_line
crates/portuale/src/remote/ledger.rs:138:    Ok(newest_ledger_line(&String::from_utf8_lossy(&output.stdout)))
crates/portuale/src/remote/ledger.rs:143:pub(crate) fn check_ledger_match(...)
crates/portuale/src/remote/ledger.rs:149:    let server = server_latest_ledger(server_ledger_base, &ctx.hostname);
crates/portuale/src/remote/ledger.rs:150:    if ledger_lines_match(client.as_deref(), server.as_deref()) {
```

Answer: yes, unaffected. `crates/portuale/src/remote/ledger.rs:75-80` (`newest_ledger_line`: `rfind` last non-empty line), used by `server_latest_ledger` at `ledger.rs:84-88` and by `read_client_latest_ledger` at `ledger.rs:138` (client side via `tail -n 1` at `ledger.rs:109` then `newest_ledger_line`), compared as single lines by `ledger_lines_match` at `ledger.rs:92-98` and enforced by `check_ledger_match` at `ledger.rs:143-160`, gated in `plan.rs:216-217` before anything ships. Growing the file from 10 to 50 kept lines does not change the newest-line comparison; no phase C change needed there beyond the doc-line wording if the owner wants it (the `last-10` docs at `ledger.rs:73,83` describe file size, not gate semantics).

Supporting declaration: `crates/portuale/src/mrg.rs:1073-1074` (flag id/long), `crates/portuale/src/remote/mod.rs:272` (id in `REMOTE_OPTION_IDS`), `mod.rs:396` (parse), `mrg.rs:2377-2379,2410` (existing parse tests). Docs: `docs/remote-merge.md:311-314,380` (strict-mode paragraph + option row) need no size change.

## OWNER QUESTION

None. The entry premise plus the runbook gap cover everything phase R found: Rust rotation (`ledger.rs:29`), shell rotation (`merge_flow.sh:212`), four doc comments (`ledger.rs:20,57,73,83`), one doc section (`remote-merge.md:299`), one size test (`tests/ledger.rs:4`). No `LEDGER_KEEP` exists yet, no third rotation, no script-text test exists yet, strict gate is newest-line-only. Portage citation question is out of scope for #1023 (backlog entry itself states Portage has no remote ledger; oracle is the owner decision of 2026-12-08 + `docs/remote-merge.md` §8).
