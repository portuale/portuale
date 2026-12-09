# Research: #1027 remote events S0 — where each closed reason is detected today

Scope: `crates/portage-util/src/event.rs`, `crates/portuale/src/events.rs`,
`crates/portuale/src/progress.rs`, `crates/portuale/src/lib.rs`,
`crates/portuale/src/remote/{ssh,preflight,ledger,client_binary,host_keys,plan,stages,binpkg_flow}.rs`.
All line numbers from the working tree on branch `backlog/1022-1028-ponte`.
No files edited (read-only).

## 1. `unreachable` (ssh rc 255)

Classifier: `crates/portuale/src/remote/ssh.rs:107-120` (`is_transport_error`):

```rust
pub(crate) fn is_transport_error(code: Option<i32>, stderr: &str) -> bool {
    if code == Some(255) {
        return true;
    }
    code.is_none()
        && (stderr.contains("Connection refused")
            || stderr.contains("Connection timed out")
            || stderr.contains("No route to host")
            || stderr.contains("Could not resolve hostname")
            || stderr.contains("Permission denied"))
}
```

An ssh exit 255 is therefore transport by code alone; stderr is only
consulted for the spawn-failure (`None`) case.

Detection points (all SSH-transport only, all with the same message shape):

- Preflight connect: `crates/portuale/src/remote/preflight.rs:348-356` —
  `let stderr = String::from_utf8_lossy(&output.stderr);`
  then `if ctx.transport == RemoteTransport::Ssh && is_transport_error(code, &stderr)`.
  Exact message (`preflight.rs:352-356`):
  `format!("mrg: client {} unreachable:", ctx.hostname)` followed by up to 5
  stderr lines each prefixed `mrg:   `. Typed as
  `PreflightError::Unreachable` (`preflight.rs:303-311`).
- Ledger read: `crates/portuale/src/remote/ledger.rs:122-130` — same
  `is_transport_error(code, &stderr)` gate, same `mrg: client {host} unreachable:`
  + 5-line tail.
- Client-binary paths: `crates/portuale/src/remote/client_binary.rs:321-327`
  (`client_file_digest`), `:388-393` (`ping_client_binary`),
  `:474-479` (`install_client_binary` mktemp) — same message.
- File sends: `crates/portuale/src/remote/ssh.rs:343-348` (`send_bytes`) —
  same message.
- Stage pulls: `crates/portuale/src/remote/stages.rs:201-206` (`pull_file`) —
  same message.

Exit-code routing: `crates/portuale/src/remote/plan.rs:550-570` (`run_remote`).
`PreflightError::Unreachable` exits 255 on the preflight-only run
(`ctx.binpkg.is_none()`, with `unreachable:true` JSON object on stdout under
`--json`, `plan.rs:553-567`), and exit 1 on a real run
(`--remote-binpkg` / resolve, `plan.rs:568-569`). `run_remote_resolve`
(`plan.rs:121-126`) maps every `PreflightError` (including unreachable) to
`eprintln!` + exit 1.

## 2. `clock_skew` (`clock_gate`)

Gate: `crates/portuale/src/remote/preflight.rs:260-301`
(`clock_gate` + `clock_gate_with`). `max_skew == 0` disables (`:284-286`).
Exact message (`preflight.rs:295-297`):

```
client/server clocks differ by {skew}s (limit {max_skew}s)
```

(`skew = server.abs_diff(client)`; deterministic test mode substitutes
`max_skew+1` for the shown value, `:290-294`.)

Wired in as a named check by
`crates/portuale/src/remote/preflight.rs:380-416` (`evaluate_preflight`):
check name `"clock-skew"`, `ok:false` + `detail = <message above>`,
`failures.push(message)` (`:394-401`); pass case pushes `ok:true` with
`"client/server clock check disabled"` or
`"client/server clocks agree (limit {max}s)"` (`:402-413`).
The six gate names are documented at `preflight.rs:88-92`.

## 3. `ledger_mismatch` (`check_ledger_match`)

Gate: `crates/portuale/src/remote/ledger.rs:144-163` (`check_ledger_match`).
Compares `read_client_latest_ledger` (`ledger.rs:103-142`) against
`server_latest_ledger` (`:85-91`) via `ledger_lines_match` (`:93-101`;
both-absent = agree).
Exact message (`ledger.rs:157-162`):

```
mrg: --remote-require-ledger-match: the client ledger provenance disagrees with the server record for {hostname}:
mrg:   client: {client or "(no ledger)"}
mrg:   server: {server or "(no ledger)"}
```

Enforced before anything ships in
`crates/portuale/src/remote/plan.rs:266-270` (`run_remote_plan`):
`if ctx.require_ledger_match { check_ledger_match(...)?; }`.

## 4. `no_writable_binary_dir` (binary gates)

Gate: `crates/portuale/src/remote/client_binary.rs:200-271`
(`evaluate_bin_gates`), via per-directory
`dir_writable_for_install` (`client_binary.rs:171-198`). Per-directory reasons
(`:180-197`):

- `client directory {dir} does not exist`
- `client directory {dir} is not writable`
- `client directory {dir}: cannot read its mode ({mode:?})`
- `client directory {dir} is world-writable without the sticky bit (refused)`

Exact final messages (`client_binary.rs:257-270`):

- With `--remote-portuale-dir`: `mrg: --remote-portuale-dir {dir}: {first reason}`
- Default pair: `mrg: no writable client directory for the portuale binary (/opt/bin and /usr/local/bin are missing, unwritable, or world-writable without the sticky bit): pass --remote-portuale-dir=<abs dir> pointing at a directory the client login can write, or run as a root login`

Both are pushed into `failures` and returned as
`(ClientBinPlan::Unresolved, failures, notes)`. Decided pre-connection from
preflight `DIR_{j}_EXISTS/WRITABLE/MODE` values; install itself
(`ensure_client_binary`, `:277-294`; `install_client_binary`, `:415-576`)
never invents a directory reason.

## 5. `arch_mismatch` (binary gates)

Gate: same function, first check
(`crates/portuale/src/remote/client_binary.rs:212-220`):

```rust
if arch_matches(pre.machine, uname_m) == Some(false) {
    failures.push(format!(
        "client architecture is {uname_m:?} but the shipped binary (--remote-portuale-binary {}) is built for {}: build the client architecture and pass it with --remote-portuale-binary",
        pre.bin_path,
        machine_name(pre.machine),
    ));
    return (ClientBinPlan::Unresolved, failures, notes);
}
```

Helpers: `arch_matches` (`:125-134`), `machine_unames` (`:95-115`),
`machine_name` (`:117-124`), ELF `e_machine` read (`elf_machine`, `:44-58`).
`uname -m` comes from the preflight `UNAME_M` value (`preflight.rs:46`,
`client_binary.rs:212`). A definite mismatch fails before any directory
reason is evaluated; unknown either side (`None`) passes the gate.

## 6. `host_key_changed` — no detection in `remote/` (confirmed), stderr IS available

Grep over `crates/` for `REMOTE HOST IDENTIFICATION` and for
`Host key verification failed` returns **zero matches**. Grep over
`crates/portuale/src/remote/` for `WARNING|IDENTIFICATION|verification
failed|host_key|host-key|HostKey` returns only the policy plumbing, none of
it a changed-key detector:

- `remote/mod.rs:56-87` — `StrictHostKeyChecking::{AcceptNew,Yes,No}` enum,
  parse, `as_ssh_value`; threaded into `RemoteContext` (`mod.rs:169`) and
  into the ssh argv (`remote/ssh.rs:80-84`,
  `StrictHostKeyChecking=accept-new|yes|no`, plus `BatchMode=yes`,
  `ConnectTimeout=`).
- `remote/host_keys.rs:1-97` — proactive `ssh-keygen -F/-l` lookups only:
  `known_host_lines`, `host_fingerprint`, `known_hosts_file`,
  `lookup_ids`, `is_first_contact`, `connection_fingerprint`. Used for the
  TOFU receipt (`preflight.rs:485-505,532-537`), never for classifying a
  failure.
- `remote/ssh.rs:107-120` (`is_transport_error`, quoted in §1) matches exit
  255 and five spawn-failure signatures; neither host-key sentence is among
  them.

So the closed-list reason `host_key_changed` has no producer today, exactly
as the backlog entry states.

Stderr availability at the failure point: **available — STOP condition not
triggered.** Both ssh drivers capture stderr piped:

- `remote/ssh.rs:152-160` (`run_script_stdin`, ssh arm:
  `.stderr(Stdio::piped())`) and `:164-169` (local arm); the child is reaped
  with `wait_with_output` (`:177-179`), so `output.stderr` is in hand.
- `remote/ssh.rs:204-214` (`run_raw_command`): `.stderr(Stdio::piped())`
  + `.output()`.

Every failure-classification site already binds it, e.g.
`preflight.rs:348-349`
(`let code = output.status.code(); let stderr = String::from_utf8_lossy(&output.stderr);`
then `is_transport_error(code, &stderr)` at `:351`),
`ledger.rs:122-123`, `client_binary.rs:320,386,473,523`,
`stages.rs:165,589`, `ssh.rs:343`, `binpkg_flow.rs:388`.
The owner decision of 2026-12-08 (parse ssh stderr with a plain `contains`
on `WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!` and
`Host key verification failed.`) can therefore be implemented at the
existing failure points (most centrally inside `is_transport_error` or
alongside it) with **no new capture path**: the bytes are already there.
No reason is dropped by this finding.

## 7. How a `progress` event is built and written (style to follow)

- Format: `crates/portage-util/src/event.rs:317-349` (`format_event`:
  `{"ev":"<name>", <fields in caller order>}`, JSON-escaped via
  `push_json_string`, `:351-374`). `progress` body:
  `event.rs:376-389` (`format_progress_line`: `phase,nodes,deps,restarts,
  max_restarts,elapsed_ms`), pinned by the contract test
  `event.rs:430-446`.
- Write: `EventSink::write_line` (`event.rs:95-114`) — one line + `\n`;
  short (≤ `PIPE_BUF`) lines are a single non-blocking `write`
  (`write_short`, `:117-134`, full-pipe `EAGAIN` drops the line, anything
  else kills the sink); long lines share one 1 s deadline (`write_long`,
  `:137-161`). A dead sink answers `false` at once forever
  (`kill`, `:191-195`; `dead` flag, `:36-37`). A failed event write never
  fails the run.
- Production path: `crates/portuale/src/progress.rs:50-61` —
  `has_sink()` gate, then `emit(line)` → `sink.write_line(line)`.
  Per-event wrappers in `crates/portuale/src/events.rs` follow the same
  guard-then-format pattern, e.g. `emit` (`events.rs:75-80`):
  `if !crate::progress::has_sink() { return; }`
  `crate::progress::emit(&formatted(ev, fields));`
  (also `task_started` `:170-175`, `pkg_done` `:181-186`,
  `MergeBracket::start` `:212-217`, `fetch` `:273-286`).
- Tests capture NDJSON the same way S1 should: pipe + leaked sink, e.g.
  `crates/portuale/src/events.rs:447-471` (`sink_on`, `read_line`,
  `read_lines`) and `crates/portage-util/src/event.rs:404-414` (`pipe`).

## 8. The sink is a no-op when `PORTUALE_EVENT_FD` is unset (and must stay one)

- `EventSink::from_env` (`crates/portage-util/src/event.rs:61-85`):
  `let raw = std::env::var_os(EVENT_FD_VAR); … let fd: RawFd = raw?.to_str()?…`
  — unset (or unparsable, or 0/1/2, or closed) yields `None`.
  The variable is removed in every case (`:63-64`).
- `crates/portuale/src/lib.rs:226-229` (`run()`): first statement
  `progress::install(portage_util::EventSink::from_env())`; `None` installs
  `None` into the process-wide `OnceLock` (`progress.rs:27,41-43`).
- `progress.rs:50-61`: `has_sink()` is `false`, `emit()` writes nothing.
  `events.rs:75-80` returns before formatting, so a sink-less run allocates
  nothing for the line; proven by `no_sink_formats_nothing`
  (`events.rs:591-622`, `FORMATTED` counter `:43-46`) and
  `no_sink_no_observability_creates_nothing` (`progress.rs:335-352`,
  also `only_a_sink_starts_one_thread…`, `:439-450`).

Anchor points for S1 (text lines that stay byte-identical; events are added
beside them): per-unit trailers
`plan.rs:330-333` (`>>> Remote {cpv}: skipped ({culprit} failed)`),
`:359-360` (`!!! Remote {cpv}: failed: {short}`), `:369-373`
(`>>> Remote summary: {m} merged, {f} failed, {s} skipped`),
`binpkg_flow.rs:570` (`>>> Remote merged {cpv}`); preflight lines
`preflight.rs:521-551` (text) and the JSON object `preflight.rs:432-456`.

## Open doubts / OWNER QUESTION

None blocking. One note for S1: several `unreachable` producers
(`send_bytes`, `pull_file`, `client_file_digest`, `install_client_binary`)
return `Err(String)` rather than a typed error like `PreflightError`, so the
closed `reason as_str()` mapping will need the `contains("unreachable:")`
(or a typed refactor) to stay exact — S1's choice, flagged here, not decided.


## Manager answers to phase-T OWNER QUESTIONs (2026-12-09, before phase C)

1. `failed` / `skipped:<reason>` scenarios: phase C must TRY one failing-unit
   scenario with existing fixtures first (e.g. a `schedppfail`-shaped merge
   failure through the remote flow under `--keep-going`, or a keep-going run
   where a dependency failure skips a dependent). Timebox the attempt: if no
   existing fixture fails at remote-merge time, keep the shape pin and record
   the gap explicitly (reviewer judges). Do not build new fixture ebuilds
   beyond reusing existing ones.
2. Harness duplication ACCEPTED: do not touch `two_hosts.rs` (closed #1028
   item). A shared-helper extraction is a future cleanup, not this item.

## Manager answers to phase-C OWNER QUESTIONs (2026-12-09)

1. Trial-flow post-preflight failures inside `run_binpkg_flow`: ACCEPTED GAP
   (documented). `binpkg_flow.rs` is outside the runbook's file list (STOP rule);
   per-unit failures are covered via `remote_unit failed` + `remote_error`.
2. Warn-path silence: CORRECT. A swallowed warning that fails nothing emits no
   ERROR event.
3. `skipped:<reason>` gap (`required_by` empty in binary plan): file as triage
   entry #1030 (resolver scope, another item). Shape pin stands.
