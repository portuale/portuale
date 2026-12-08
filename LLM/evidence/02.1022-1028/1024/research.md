# #1024 phase R research (REV-B, read-only)

Branch `backlog/1022-1028-ponte`. All citations are current working-tree line numbers (commit base d711ec83, may drift). Answer order follows the brief.

## 1. Checks `evaluate_preflight` makes, and the result type

`evaluate_preflight` (`crates/portuale/src/remote/preflight.rs:242-259`) = `preflight_gates` (`preflight.rs:90-148`) **plus** the clock gate (`preflight.rs:251-257`). The checks, in order:

| # | Check name | Source | Hard? | Failure condition | Emitted failure text (byte-exact) |
|---|---|---|---|---|---|
| 1 | **bash version** | `preflight.rs:93-105` | fail | `BASH_MAJOR<5`, or `5.<3` | `client bash is {major}.{minor}, need 5.3 or better` |
| 2 | **tool floor** (18 tools) | `preflight.rs:106-133` | fail | `TOOL_<t> != yes` for any of `tar mkdir rm cat chmod ln find grep sed cmp stat readlink id tail sha256sum mv uname mktemp` | `client is missing /bin/{tool}` (one per missing tool) |
| 3 | **ROOT writable** | `preflight.rs:134-136` | fail | `ROOT_WRITABLE != yes` | `client target ROOT is not writable` |
| 4 | **WORKDIR usable** | `preflight.rs:137-141` | fail | not `writable`/`creatable`; or key absent | `client workdir is {other}` / `client workdir check missing from preflight output` |
| 5 | **VDB present** | `preflight.rs:142-146` | **warn only** | `VDB_DIR != yes` | warning: `client vdb not found under the target ROOT (stateless degrade, slice 5)` |
| 6 | **clock skew** | `clock_gate` `preflight.rs:152-191`, called from `evaluate_preflight:251-257` | fail | `max_skew != 0` and `|server-client| > max_skew` (fails **open** on missing/unparsable `CLIENT_TIME`) | `client/server clocks differ by {shown}s (limit {max_skew}s)` |

Notes:
- The preflight script itself never exits nonzero on a failed check: it has no `set -e` and only `echo`s `KEY=VALUE` (`preflight.rs:7-8`, script `15-71`). "Check failed" is data on stdout, not a process status.
- **The type that holds the result is just `(Vec<String>, Vec<String>)`** — `(failures, warnings)` (`preflight.rs:242-245`, `90-91`). Each entry is an already-formatted `String`; **there is no per-check name / ok / detail structure today.** Phase C must introduce one (the runbook's JSON wants `{"name","ok","detail"}`), so `preflight_gates`/`evaluate_preflight` have to be refactored to emit structured checks while keeping the same detail text.
- Binary gates are **not** part of `evaluate_preflight`; they are applied separately in `run_remote_resolve` (`plan.rs:95-109`) and in `run_remote` (`plan.rs:504-521`) only when `ctx.binpkg.is_some()`. The preflight-only run (`ctx.binpkg == None`) applies **only** checks 1–6 above (`plan.rs:501-503,504`).

## 2. What `run_preflight_inner` returns when ssh cannot connect; telling 255 from a failed check

`run_preflight_inner` (`preflight.rs:200-239`) returns `Result<(HashMap<String,String>, Option<BinPreflight>), String>`.

- **A failed *check* is never an `Err`.** The script exits 0; gate failures live in the parsed map and are turned into failures by `evaluate_preflight`. So an old bash / unwritable ROOT / skew still returns `Ok((values, bin))`.
- **`Err(String)` is produced only for infrastructure:** when `!output.status.success()` (`preflight.rs:218`):
  - **transport / unreachable** — `is_transport_error(code,&stderr)` true → `mrg: client {host} unreachable:` + up to 5 stderr lines prefixed `mrg:   ` (`preflight.rs:219-225`);
  - **remote command failed, not transport** — `mrg: client preflight command failed (exit {code}):` + stderr (`preflight.rs:226-233`).
  - local: `run_script_stdin` spawn/write/wait failure → `mrg: local preflight command failed: {message}` (`preflight.rs:209-215`); over ssh the spawn failure is `mrg: cannot spawn ssh: …` (`ssh.rs:162`).
- **The 255 test** is `is_transport_error` (`ssh.rs:110-120`): `true` if `code == Some(255)` (line 111), **or** `code.is_none()` **and** stderr contains one of `Connection refused` / `Connection timed out` / `No route to host` / `Could not resolve hostname` / `Permission denied` (114-119). A closed loopback port produces ssh exit **255** (`Some(255)`), caught by the first branch.
- **Critical for phase C:** the 255-vs-other distinction is inspected *inside* `run_preflight_inner` and then **flattened into a plain `String`** (219-233). By the time `run_remote`'s `Err(message)` arm (`plan.rs:492-498`) sees it, `code` is gone. To return 255 **only** for unreachable, C must either return a typed error (e.g. an enum `Unreachable(String) | CommandFailed(String)`) or otherwise carry an `unreachable: bool` out of `run_preflight_inner`. Do not pattern-match the message text.
- `is_transport_error(Some(1))` is **false** (`tests/ssh.rs:42`); a non-255 remote-command failure must stay a "failed run" (exit 1), not unreachable (255).

## 3. How `--json` is declared, and what reads it today for a remote run

- **Declared** in `mrg.rs:132-141`: `Opt { id: "json", long: "--json", kind: Kind::Flag, choices: &[], help: "with --check-world: …; with --plan-world: …" }`. It is an ordinary flag, **not** an action (`ACTION_IDS`, `mrg.rs:56-70`, omits it).
- **Parsed into**: clap's `ArgMatches` under id `"json"` (`matches.get_flag("json")`). It is **not** a field of `RemoteContext` (`remote/mod.rs` has no json field; `check_remote` `mod.rs:292-…` never reads it).
- **Read today** at exactly three places: `mrg.rs:1453` (the refusal guard), `check_world.rs:35`, `plan_world.rs:110`. It is also forwarded verbatim to the emerge codepath by `to_emerge_argv` for any flag whose id is not `remote_*`/`vdb_*` (`mrg.rs:1303-1306`; skip rules at 1290-1300).
- **Ordering** in `mrg::run` (`mrg.rs:1441-1493`): `check_world` (1446) → `plan_world` (1447-1452) → **`json && !status` guard (1453-1456)** → `sort` (1457-1462) → `check_remote` dispatch (1463). The guard fires **before** any remote dispatch.
- **What a remote run does today:**
  - `mrg --remote-hostname=H --json` (preflight-only): hits the guard → prints `mrg: --json needs --check-world or --plan-world`, **exit 2**. So it is **refused**, never reaching `run_remote`.
  - `mrg --remote-hostname=H --json --status`: `!get_flag("status")` is false, the guard is skipped, control falls to `check_remote` → `run_remote_cli` → `run_remote`. **`--json` is silently ignored** (no reader in `remote/`).
  - Remote `--pretend` (routes locally, `mrg.rs:1484-1486`): with `--json --status`, `to_emerge_argv` would forward `--json` into `pretend::run` (pre-existing oddity).

Phase C must therefore route `--json` for the preflight-only remote run (adjusting/bypassing the 1453 guard for that case) and must not introduce a *new* place where `--json` is silently swallowed.

## 4. Tests that read the preflight text; exact bytes to keep

**Rust tests do not assert the report text.** `remote/tests/preflight.rs` exercises `clock_gate`, `preflight_gates`, `preflight_script`, `unpack_script` (lines 3-199) and the merge driver — it never greps `>>> Remote preflight`. `remote/tests/client_binary.rs` asserts only `install-bin` lines and `.status.code()` (e.g. `276-281`, `294-299`, `348-353`). So the `>>> Remote preflight` bytes are pinned **only in pmtest**.

Pinning/reporting bytes in `portuale/crates/portuale/src/remote/preflight.rs` that must stay byte-identical:

- **ok** (`:285`, stdout): `>>> Remote preflight {hostname}: ok\n` → for `127.0.0.1`: `>>> Remote preflight 127.0.0.1: ok`
- **failure header** (`:288`, stderr): `mrg: remote preflight {hostname} failed:\n`
- **failure detail** (`:290`, stderr): `mrg:   {failure}\n` (three spaces after `mrg:`)
- **warning** (`:282`, stdout): `mrg: warning: {warning}\n`
- **unreachable** (`:220-223`, stderr): `mrg: client {hostname} unreachable:` then per stderr line `\nmrg:   {line}` (≤5 lines)
- **TOFU** (`:275-278`, stdout): `mrg: added new host key for {hostname}:` then `mrg:   {line}`

pmtest consumers (`pmtest/pytests-contract-suite/test_portuale.py`):
- `test_mrg_remote_preflight_ok_against_loopback_sshd` (`:745-765`): `:762 returncode==0`; `:763` `">>> Remote preflight 127.0.0.1: ok" in result.stdout`; `:764` `"Permanently added"`; `:765` `"mrg: added new host key for 127.0.0.1:"`.
- `test_mrg_remote_preflight_known_host_stays_quiet` (`:768-790`): `:782`/`:788` returncode 0; `:789` same ok substring; `:790` no `"Permanently added"`.
- `test_mrg_remote_unreachable_client_is_exit_1` (`:793-803`): **`:802 returncode == 1`**, `:803` `"unreachable" in result.stderr`.
- `test_mrg_remote_unwritable_root_fails_preflight` (`:806-817`): `:816 returncode == 1`, `:817` `"not writable" in result.stderr`.

Also (non-test) prose captures of `>>> Remote preflight localtest: ok`: `LLM/evidence/02.1021/captures/{B-real-binary,D-real-source,H-real-server-cfg}.stdout:1` and `differential-test-bed/findings/l4.md:155`. If the per-check lines are added *before* the ok line, the substring assertions at `:763`/`:789` still pass (they use `in`).

## Extra: `run_remote_cli` real-run exit code today + the test that will pin it

`run_remote_cli` (`plan.rs:9-23`): `--remote-binpkg` → `run_remote` (`:15`); no atoms, no binpkg → `run_remote` preflight-only (`:19-21`); atoms → `run_remote_resolve` (`:22`). The **real-run** paths are `--remote-binpkg` and the resolve path; both call the same helpers as preflight-only.

- `--remote-binpkg` / `run_remote`: on `run_preflight_inner` `Err` it `eprintln!`s and returns **`ExitCode::from(1)`** (`plan.rs:492-498`). After a passing preflight it returns `run_bundle_stage`'s code (`:526-531`).
- resolve / `run_remote_resolve`: on `Err` it `eprintln!`s and returns **`ExitCode::from(1)`** (`plan.rs:83-89`).

So **today an unreachable client exits 1 on both real paths, exactly like the preflight-only run.** Phase C must return 255 only when this is the preflight-only invocation. Since `run_remote` is shared, the discriminator inside its `Err` arm is **`ctx.binpkg.is_none()`** (preflight-only ⟺ no `--remote-binpkg`; atoms never reach `run_remote`). `run_remote_resolve` keeps 1 unconditionally. Non-transport errors (command-failed / spawn / local) must stay 1 even on the preflight-only path.

**The pinning test does not exist yet** — the only unreachable contract test is the preflight-only `test_mrg_remote_unreachable_client_is_exit_1` (`test_portuale.py:793`). Phase T must add one, e.g. `mrg_remote_binpkg_unreachable_client_keeps_exit_1` in `crates/portuale/src/remote/tests/preflight.rs`, spawning the built binary (`s8_portuale_bin`, `tests/mod.rs:657-659`; pattern `s8_run`, `:727-769`) with `--remote-transport ssh --remote-port 1 --remote-timeout 2 --remote-binpkg <fixture>` and asserting `output.status.code() == Some(1)` + `"unreachable"` on stderr. It is a regression guard (green before and after C). Use `status.code()` on a spawned child: `std::process::ExitCode` has **no stable accessor**, so an in-process `ExitCode` cannot be asserted — this is why `client_binary.rs` already spawns and reads `.status.code()`.

## Issues / OWNER QUESTIONs found in research

1. **[Critical — contract conflict, needs owner ruling]** pmtest `test_mrg_remote_unreachable_client_is_exit_1` (`test_portuale.py:802`) pins **exit 1** for a *preflight-only* unreachable run (its own docstring already says "rc-255 rule" — a known mismatch). #1024 changes that same path to **255**, so this test's expected value must change 1→255. The batch rule "Never edit an existing test's expected value" forbids that without an owner decision. Phase C cannot be green while `:802` still expects 1. → **OWNER QUESTION**: authorize updating `:802` to 255 (and, optionally, renaming the test), and confirm the real-run 1 is pinned by the new test above.
2. **[Important — feasibility]** `serde_json` is **not** a dependency of `crates/portuale` (`crates/portuale/Cargo.toml:15-198`; dev-deps only `portuale-agent-proto`, `bzip2`). Runbook T(c) says "parse the JSON with `serde_json`, which the workspace already uses" — true elsewhere (`crates/portuale-agent`, `crates/sestante`, `crates/portage-util`) and locked, but to use it in a `crates/portuale` test, `serde_json = "1"` must be added to `[dev-dependencies]` (`Cargo.toml:188-198`). Cargo.toml is not in the Item 3 file list. → **OWNER QUESTION**: allow that one-line dev-dependency, or accept a substring assertion instead of real JSON parsing.
3. **[Important — design constraint for C]** "`--json` prints one object on stdout and nothing else on stdout" (runbook T(c)) conflicts with today's `--json`-less stdout: TOFU (`preflight.rs:275-279`) and warnings (`:281-283`) go to **stdout**. Under `--json` those must be suppressed or folded into the object, else the "nothing else on stdout" assertion fails.
4. **[Important — shared function]** `print_preflight_report` is used by all three paths (`plan.rs:113,115,523,525`). Reformatting it must not regress the resolve/binpkg output or their exit codes (those pmtest tests don't assert the ok line, but keep changes additive: per-check lines **before** the final ok line, as the entry requires). The per-check restructuring of `preflight_gates`/`evaluate_preflight` must keep the exact failure-detail strings in §1 so `:817` `"not writable"` still matches.
5. **[Minor — docs]** There is no literal "exit 1 covers both an unreachable client and a failed gate" sentence in `docs/remote-merge.md`. The clauses to reconcile are §4 return-code discipline (`:145-149`), §10 report exit codes (`:239-241`), §5.5 fail-early (`:402-406`), and there is **no `--json` row** in the §10 option table (`:353-390`) to update — the docs phase must add one for the preflight-only run.
6. **[Minor]** Fixture integrity is N/A: #1024 adds no ebuild/binpkg; tests use the local transport and the existing loopback sshd, so no `metadata/md5-cache` work and no `sys-libs/glibc`+`app-shells/bash` merge-path gate (no merge-path change).

## Commands / evidence run
Read-only inspection only: `read`/`grep` over `crates/portuale/src/remote/{preflight,plan,ssh,mod}.rs`, `mrg.rs`, `remote/tests/{mod,preflight,client_binary,plan,ssh,stages}.rs`, `docs/remote-merge.md`, `crates/portuale/Cargo.toml`, `pmtest/pytests-contract-suite/test_portuale.py`, and the runbook Item 3/§1. No files written.

