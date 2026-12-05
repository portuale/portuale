# crates/portuale/src/deterministic.rs
The single switch behind backlog #989: `PORTUALE_DETERMINISTIC=1` is the only
thing allowed to remove or normalise a non-deterministic value. Without it a
run prints the measured value whether or not stdout is a terminal; the two
modes run the same code and differ only in the value.

The variable is read here only. `grep -rn PORTUALE_DETERMINISTIC crates/`
(2026-12-05) finds no other reader; keep it that way.

## fn enabled

- Reads `PORTUALE_DETERMINISTIC` once into a `OnceLock<bool>`. The value is
  parsed by `parse`; only the exact string `1` enables the mode (`0`, empty,
  `true`, `yes`, unset and anything else leave it off). This is the owner
  decision of 2026-12-05: an explicit, single opt-in, not a general truthiness
  test.
- The mode is process-wide and cannot be flipped after the first read. The
  contract suite sets the variable before it starts each run (plan Task 2);
  nothing in the product sets it.

## fn parse

- `Option<&str> -> bool`, comparing against `"1"`. Private so the tests
  exercise the decision without touching the process environment, which is
  shared by the test threads. `only_one_enables` pins the false cases
  (`None`, `"0"`, `""`, `"true"`) and the true one (`"1"`).

## const PLACEHOLDER_SECONDS

- `0.0`, the value the timing lines print in the mode (owner question 1 (b) of
  the plan: a fixed `0.00`, not the old cut form, so the same `format!` runs
  in both modes). The caller is `pretend::merge_list::timing_line_since`.

## fn seconds

- `seconds(real)` returns `PLACEHOLDER_SECONDS` in the mode and `real`
  outside it. `seconds_with(enabled, real)` is the injectable form the tests
  use, so `seconds_passes_the_real_value_through_when_off` never reads the
  environment either.
- Called by `pretend::merge_list::timing_line_since` (plan Task 3), the only
  timing source; the `#[allow(dead_code)]` of Task 1 is gone.

## Inventory: `is_terminal()` sites (2026-12-05, at `2e45972a`)

Command: `grep -rn "is_terminal()" crates/portuale/src --include=*.rs | grep
-v /tests/`. The `crates/sestante` hits are another binary and out of scope.

| Site | What the check gates | Decision |
|---|---|---|
| `color.rs:297` | Colour on/off: `TERM=dumb` or stdout not a tty disables the ANSI escape bytes. Follows the terminal, as Portage does. | `feature` |
| `title.rs:42` | Sets and restores the terminal title on stderr; stderr must be a tty, `$TERM` must match and `FEATURES` must lack `notitles`. Follows the terminal. | `feature` |
| `ebuild_merge/from_binpkg.rs:895` | `merge_term_columns`: runs `stty size` only when stdout is a tty, else width 80. Follows the terminal. | `feature` |
| `pretend/merge_list.rs:406` | `timing_line`: measured seconds printed only when stdout is a tty; everywhere else the value is cut (`took (backtrack: B/M).` / `took .`). This is the known cut. | `mode` |

Backlog #989 removed that check: `timing_line` now always prints the value,
fixed by the switch, so `pretend/merge_list.rs` has no `is_terminal()` call
left. The other three `mode` rows are Task 4's.

## Inventory: clock sites (2026-12-05, at `2e45972a`)

Command: `grep -rln "SystemTime::now\|Instant::now" crates/portuale/src |
grep -v /tests/`. The grep also catches inline `#[cfg(test)]` modules (there
is no `crates/portuale/src/tests/` directory); test-only lines are listed and
are `no output`.

The decision rule: `mode` when the value (or a path or difference built from
it) is formatted into stdout/stderr, so two otherwise identical runs can
differ there; `no output` when it stays in a file, a socket message, a tar
header, an event-fd line, an internal timer or a test assertion. `feature`
does not occur among the clock sites.

| Site | What the value feeds; does it reach stdout/stderr? | Decision |
|---|---|---|
| `global_updates/binpkg.rs:1679` | `now_secs()`: the binpkg `Packages` `TIMESTAMP` header and fresh tar member mtimes. Files only. | `no output` |
| `portageq/monitor.rs:69` | `now_f64()`: `elapsed`/`build_elapsed` fields of the observability JSON snapshot (file/socket). `portageq jobs` prints no time. | `no output` |
| `progress.rs:96` | `start` of the progress timer; only `elapsed_ms` in the event-fd line and the monitor snapshot. | `no output` |
| `progress.rs:383,394,505,506` | Inline tests: wait deadlines. | `no output` |
| `events.rs:170,229,314,542,616,661` | `duration_ms` and the fetch throttle; they go to the `PORTUALE_EVENT_FD` sink (or are test-only). Not stdout/stderr. | `no output` |
| `elog.rs:216` | `utc_stamp()`: names a saved elog file (`<pf>:<stamp>.log`) and stamps `summary.log`. The returned path is not printed; the `Log file:` line names the build log, not the elog file. | `no output` |
| `elog.rs:474` | `rfc2822_now()`: the mail `Date` header. Mail body, not stdout/stderr. | `no output` |
| `elog.rs:545` | MIME boundary token (pid + nanos) in a multipart mail body. | `no output` |
| `vdb_rw.rs:39` | `now_ns()`: FUSE file timestamps seen by other processes. | `no output` |
| `ebuild_package.rs:393` | `now_unix_time()`: the binpkg `Packages` `TIMESTAMP` header. File only. | `no output` |
| `emerge_getbinpkg.rs:684` | `unix_now()`: the binhost cache TTL check and the `DOWNLOAD_TIMESTAMP` header. The notes (`Local copy ... is stale ...`) carry no time. | `no output` |
| `emerge_getbinpkg.rs:4440,5166` | Inline tests: elapsed measurement and a cache fixture. | `no output` |
| `fetch.rs:642,785,927` | `.mirror-cache.json` and `layout.conf` freshness; the cached timestamp is compared, never printed. | `no output` |
| `remote/plan.rs:441` | The client ledger line's `ts`; written to the ledger file, not printed. | `no output` |
| `remote/preflight.rs:225` | `server_time` for `clock_gate`; on a skew over the limit the message `client/server clocks differ by {skew}s (limit {max}s)` is printed to stderr by the preflight report. Only that failure diagnostic varies. | `mode` |
| `remote/client_binary.rs:443` | A temp file name (pid + nanos); the error text does not include the name. | `no output` |
| `ebuild_phases/scheduler_registry.rs:188` | Inline test: the kill bound's elapsed check. | `no output` |
| `ebuild_phases/post_install_meta.rs:68` | `BUILD_TIME`, written to `build-info/` and the consolidated VDB metadata. File only. | `no output` |
| `ebuild_phases/signal_exit.rs:228` | The grace loop for a signalled run; prints `Exiting on signal {sig}`, never the elapsed time. `signal_exit.rs:290,293,301,304,357,360,398,459,576` are inline tests. | `no output` |
| `emerge_build/logs.rs:96` | The `.logid` mtime (this call is the fallback) stamps the build log name; `elog` prints `Log file: <logdir>/…<stamp>.log` on stdout when `PORTAGE_LOGDIR` is set, and that real path contains the stamp. | `mode` |
| `helpers/gpkg.rs:626` | gpkg tar member mtimes. Package file, not output. | `no output` |
| `test_watchdog.rs:73,79` | Test-only watchdog (`#[cfg(all(test, target_os = "linux"))]`): prints the idle seconds to stderr only when a unit-test run has made no CPU progress, then exits 124. Not product output and never part of a normal run. | `no output` |
| `pretend/merge_list.rs:393` | `RESOLUTION_START`; `timing_line` and `Ledger::resuming` print the elapsed seconds on stdout. The known cut. | `mode` |
| `vdb_fuse.rs:140` | `TimeOrNow::Now` -> FUSE file timestamps. | `no output` |
| `vdb_ipc.rs:216` | `publish_pointer`'s temp file name (pid + nanos); not printed. | `no output` |
| `vdb_ipc.rs:281` | `make_private_dir`'s directory/socket name `portuale-vdb-ipc-<pid>-<nanos>`; the path is printed in the IPC error texts (`cannot reach the parent mrg over …`, `names no socket`, `is stale: its socket …`). Only those diagnostics vary. | `mode` |

## Task 4 (applied 2026-12-05)

- `pretend/merge_list.rs` was handled by Task 3, not Task 4.
- The three conditional `mode` sites now route their value through the switch,
  each with a both-mode test:
  - `emerge_build/logs.rs`: the build-log stamp (`PLACEHOLDER_STAMP`,
    `00000000-000000`) inside `* Log file: <logdir>/…<stamp>.log`
    (`the_log_file_stamp_is_fixed_only_in_the_deterministic_mode`).
  - `remote/preflight.rs`: the clock-skew line prints `max_skew + 1` in the
    mode, so it still reads as a failure
    (`the_clock_skew_line_differs_only_in_the_value_between_the_modes`).
  - `vdb_ipc.rs`: the printed socket path (`PLACEHOLDER_SOCKET_PATH`,
    `/tmp/portuale-vdb-ipc-0-0/s`); directory creation and the pointer file
    keep the real path
    (`request_errors_differ_only_in_the_socket_path_between_the_modes`).
- No pmtest pin embeds any of the three values (`grep` for `clocks differ`,
  `portuale-vdb-ipc`, and the `Log file:` stamp finds only globs/regexes that
  accept the placeholder), so Task 4 changed no pmtest file.
- No other clock site prints a time, pid or temporary path, so Task 4 has
  nothing else from this inventory.
