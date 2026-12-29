# crates/portuale/src/remote/preflight.rs
Read-only preflight gates checked before a remote merge, plus the bundle unpack driver.

## fn preflight_script
- `bin` is the `(dirs, candidates)` pair from the client-binary search (slice 8.1, backlog #326 D5): per candidate the full digest or `missing`, plus `uname -m` and each directory's existence, writability and octal mode. `None` skips the binary section (local transport without the override installs nothing, so there is nothing to report).

## struct PreflightCheck
- One gate result: `name` is one of `bash-version`, `tool-floor`, `root-writable`, `workdir-usable`, `vdb-present`, `clock-skew`; `detail` keeps the legacy gate strings byte-identical so the existing stderr summary and the pmtest substring pins keep matching.

## struct PreflightOutcome
- The structured grading result: `checks` plus the flat `failures`/`warnings` the report prints. One grading pass builds all three, so the per-check lines, the JSON object and the summary lines cannot drift.

## fn grade_preflight
- One check per gate, except the tool floor: a single ok line when all 18 tools are present, one failing check per missing tool (same detail strings as the legacy per-tool failures, same order). `vdb-present` lands in `warnings`, never in `failures`.

## fn grade_preflight
- Test-only shim over the grader (the gate unit test pins the legacy pair); the report paths use `evaluate_preflight`.
- A missing vdb only warns: the slice-1 run owns no payload, and the placement matrix plus the stateless degrade land in slice 5 (see docs/remote-merge.md §7).

## enum PreflightError
- `Unreachable(String)` is an ssh transport error (exit 255 or its fatal stderr signatures via `is_transport_error`); `Failed(String)` is any other command failure, including spawn/write/wait and the local transport. The exit-code decision matches on the variant, never on message text.

## fn clock_gate
- The measured `server_time.abs_diff(CLIENT_TIME)` decides the gate (`0` disables it) and the failure text prints that skew.
- Deterministic mode (#989, Task 4): with `PORTUALE_DETERMINISTIC=1` the printed skew is `max_skew + 1`, the smallest value the gate rejects, so the line still reads as a failure and only the number moves; the decision still uses the measured skew. `clock_gate_with(deterministic, …)` is the seam for the both-mode test `the_clock_skew_line_differs_only_in_the_value_between_the_modes`; the public `clock_gate` reads `deterministic::enabled()`.

## fn evaluate_preflight
- Returns the structured outcome: the graded checks plus the clock gate appended last. The clock ok line states the limit (or that the check is disabled at `0`).

## fn preflight_json
- Single-line object with stable key order (`host`, `ok`, `checks`, `unreachable`; per check `name`, `ok`, `detail`), details escaped by the shared `pretend::json` serializer. `ok` reflects the hard gates only: `vdb-present` may read `ok:false` while the top-level `ok` stays true, because it warns only.
- Takes a `PreflightJsonArgs` struct (`hostname`, `checks`, `ok`, `unreachable`); `ok` stays an explicit field because the warn-only gate makes it underivable from the checks.

## struct PrintPreflightReportArgs / fn print_preflight_report
- Text mode prints the per-check `mrg:   <name>: ok|fail <detail>` lines first, then the unchanged TOFU receipt, warnings and ok/failed summary.
- `--json` (preflight-only remote run only) prints just the object on stdout; the TOFU receipt and warnings move to stderr and the failure summary stays on stderr, so stdout is one line.

## fn run_preflight_inner
- The S8.1 gates decide on the binary facts (`None` when the run skips those gates by design).
- The `json` flag only reroutes the client-stderr passthrough (stdout in text mode, stderr under `--json`); over ssh the first-contact "Permanently added" line still reaches stdout in text mode.

## fn unpack_script
- The `build-info/CONTENTS` gate is deliberately absent here (fixture binpkgs lack it; Portage-built ones carry it): slice 4's merge owns that check, where a missing `CONTENTS` is genuinely unmergeable.

## fn preflight_script: the work directory
#1465. `others_can_write` checks the owner of the name itself (`stat`) and of what it points to (`stat -L`), so a planted symlink to a root-owned directory is refused too; the owner must be root or the login user. The preflight is the one step every remote flow runs before its first write; it no longer removes the directory it made, because another user could make it again before the first write.

## fn unpack_script: modes
#1481. The work directory is made 0700 and each unit directory is set to 0700, also below a work directory that already exists: it holds the unpacked package. Portage does the same for `PORTAGE_BUILDDIR` (`prepare_build_dirs.py`, `prepare_build_dirs`, `PORTAGE_WORKDIR_MODE`). The `chmod` comes after `tar -xpf`, which restores the mode the server packed.
