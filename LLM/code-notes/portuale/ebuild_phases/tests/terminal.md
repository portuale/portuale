# crates/portuale/src/ebuild_phases/tests/terminal.rs
Context moved out of the code comments.

## module
- Backlog numbers removed from the comment (original text): Phases and the controlling terminal (backlog #408).  Oracle: a probe under a real pty (`LLM/evidence/2026-10-18-408-s0/`): `bash -i -c true` in a `process_group(0)` child stops with SIGTTIN even with stdin on `/dev/null`; it finishes in the parent's group or under `setsid`. Portage: `bin/pid-ns-init` (`os.setsid()`), `doebuild.py` (`_global_pid_phases`).  Each test re-executes this test binary in a child that owns a fresh pty as its controlling terminal; the `#[ignore]`d `inner_*` tests are the bodies that run there.

## fn open_pty, fn run_with_pty (#1115)
- Cause of the intermittent failure: glibc `ptsname` returns one static buffer, and the library's pty tests (here and `ebuild_merge/tests/from_binpkg.rs`) run in parallel. A test could open another test's slave: `TIOCSCTTY` then fails with `EPERM` (the pty already controls that test's session), and the other test types into a pty its child does not read, so the phase looks stopped. All pty tests use `test_pty::slave_path` (`ptsname_r`).
- The parent opens the slave with `O_NOCTTY` (hardening: a parent that leads a session without a terminal would otherwise take it).
