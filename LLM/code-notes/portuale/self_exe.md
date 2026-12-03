# crates/portuale/src/self_exe.rs
The running binary's path, resolved once for `PORTUALE_BIN` re-execs.
It also resolves the `portuale` binary itself when the library runs inside
another front end.

## module
- Resolved once (#331) because Linux reports a replaced or unlinked running executable as `<path> (deleted)` (`/proc/self/exe`): asking `current_exe()` after a `cargo build`, or after `emerge` merged a new portuale over the running one, exports a path that does not exist and every later phase dies.
- Every phase and generated script reaches portuale again through `PORTUALE_BIN` (the `portageq-wrapper` shim, the `__helper` shims).
- Portage re-execs nothing of its own: its helpers are files under `PORTAGE_BIN_PATH`, which a portage merge replaces in place, so later phases simply run the new files. Resolving the path once at startup gives the same behaviour.

## fn portuale_bin
- The library also links into `sestante` (`qpkg`/`quickpkg` build, #916), where `current_exe()` is the host binary, which cannot answer `__helper` (`sestante: unknown applet "__helper"`, no `XPAKSTOP` trailer). Resolve the real binary instead: an explicit `$PORTUALE_BIN` file first (a nested phase reuses the outer value; stale values fall through), then the running binary when it is already `portuale`, then a `portuale` beside it (the installed pair ships in one directory; the grandparent covers the test harness under `deps/`), then `PATH`. Falls back to the running binary when nothing else names a file. Same beside-executable precedent as sestante's `eixsource.rs` `portuale()`. Under `cfg(test)` the harness stands in for the binary (the `ssh` local-transport test pins `current_exe`), so the resolution runs for real front ends only; the pure helpers stay unit-tested.
- `main` calls `self_exe` before any phase can run.
