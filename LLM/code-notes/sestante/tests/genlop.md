# crates/sestante/tests/genlop.rs
Context for the sestante genlop tests.

## fn pretend_without_packages_reports_nothing_pretended (#1127)
- `genlop -p` without package arguments reads stdin when it is not a terminal (as genlop 0.30.12 reads piped `emerge -p`). Run in-process, that is the test harness's own stdin: with a pipe nobody closes, `cargo test` hung. The test runs the binary with a null stdin; the applet is unchanged.
