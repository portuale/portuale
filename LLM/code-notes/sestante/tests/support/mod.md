# crates/sestante/tests/support/mod.rs
Context for the shared test helpers.

## fn write_exec (#1126)
- `check_reports_a_healthy_toolchain` failed with `gcc -dumpmachine: cannot run: Text file busy (os error 26)` (2 of 200 runs of the `crossdev_exec` binary). The test wrote the stub with `fs::write` in the multi-threaded harness; a process forked by another test holds the write descriptor until its own `exec`, and executing the file meanwhile is `ETXTBSY`. A child shell does the writing, so no other test can inherit the descriptor. The same idea as the `cp` in `portuale/src/ebuild_phases/tests/phase_runs.rs`.
