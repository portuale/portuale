# crates/portuale/src/ebuild_phases/signal_exit.rs
What `SIGINT`/`SIGTERM` does to a running build and to a merge.

## module
- Portage prints `\n\nExiting on signal N\n` in the handler and asks the scheduler to terminate (`Scheduler.py:1432-1438`); `actions.py:4371-4376` does the same for the early actions. portuale keeps the same message and exit code `128+N`.
- The gate exists because a merge copies a package into `$ROOT` in the emerge process with no live phase: a watcher that exits as soon as it sees the signal leaves the copy half done. The copy and the VDB publish must finish first (#980).
- The gate tests are hermetic: a private `GateSync` (`Box::leak`) and a private `LiveMap::default()`, a thread calling `terminate_and_exit` directly, no `ExitOnSignalGuard` and no `libc::raise`. `cargo test -p portuale` runs every module in one process, and another module's `source_merge` test installs a guard whose watcher would act on a raised signal. The real handler-to-watcher wiring stays covered by the contract tests and by the existing direct `terminate_and_exit` test.
- The signal tests hold `TEST_LOCK` for `EXIT_CODE` and the thread-local section depth, and each resets `EXIT_CODE`. A watcher is joined before the lock is released.
- `replacing_merge_with_signal_does_not_deadlock` covers the removal side: an outer section stands for the merge that owns the replace loop, then the test takes the removal section, runs a real `unmerge_one_installed` on a hand-written VDB entry, and asserts the watcher still waits until the outer section is dropped. The removal section is opened with `open_critical_section` on the private gate rather than `merge_critical_section()`, so the test never participates in another module's process-wide `open` count. A real `execute_unmerge` is not used: it installs the real guard, whose watcher calls `std::process::exit`, exactly the mechanism the ruling keeps out of the unit test.
- The handler is installed with `SA_RESTART`. The copy runs in the emerge process, so a signal must not turn an interrupted `read`/`copy_file_range`/`stat` into a merge error: that aborts the merge before the section can finish and leaves the half-copied package the gate exists to prevent. Python retries interrupted syscalls (PEP 475), so Portage's in-process merge behaves the same way.

## struct ExitOnSignalGuard
- Holds the previous actions so `Drop` can restore them; `Drop` also stops and joins the watcher. The watcher polls `RECEIVED` every 50 ms and sets `SIG_IGN` for both signals before shutting down, so a second `^C` cannot interrupt the exit (Portage's handler does the same, `Scheduler.py:1433-1434`).

## fn terminate_and_exit
- Takes the live map and gate explicitly so the tests can inject private ones; the watcher passes `live()` and `gate()`. Prints first (the user sees it immediately even when a merge is long), marks the gate signalled, waits for `open == 0`, then runs the phase sweep (`SIGTERM` every registered child, up to `GRACE`).
- Poison recovery: a panic in a merge must not block the exit, so every gate lock goes through `lock_gate` (`into_inner`). A guard dropped while unwinding still lowers `open`.

## struct MergeCriticalSection
- Stores the gate it opened: `Drop` must lower that gate's `open` and wake its watcher, and the tests use a private gate. `_not_send` (`PhantomData<*const ()>`) keeps the guard `!Send`, so the thread-local depth always belongs to the thread that drops it.
- Drop lowers the thread's depth; at zero it lowers `open` and wakes the watcher when `signalled` is set.
- Why a counter with a condvar and not `RwLock`: a merge section is the reader role and the watcher the writer role, but `std::sync::RwLock` promises no writer priority. A nested read could wait behind the watcher's write while the watcher waits for the outer read, which deadlocks; a new reader after the signal could also starve the exit. The explicit `open`/`signalled` state says exactly what the watcher waits for, and `Condvar` wakes it only at zero.
- Why nesting is allowed: `unmerge_replaced_same_slot` runs inside a merge section and may open its own. A nested section on the same thread increments the depth only, so the thread never waits on itself; the watcher still waits for the outermost guard.
- Why no timeout: owner decision 2026-12-04 for #980. A long copy or a slow `pkg_prerm`/`pkg_postrm` of the replaced version must finish; a timeout would recreate the half-package this solves. A hung hook inside the section therefore keeps the run alive until the user sends `SIGKILL` (accepted, Review Focus 1).

## fn merge_critical_section
- Product entry point: opens a section on the process-wide gate. `merge_after_install` and `merge_binpkg` hold one from before `merge_tree` until `publish_merged_entry` returns; the binpkg path passes the guard by value into `merge_binpkg_finish` because the copy and the finish are separate calls on the same thread. Both run inside the guard `run_merge_plan` now installs for the binary drivers.
- `execute_unmerge` also holds one around each package's `unmerge_one_installed` call, so a signal during `emerge -C`/`--depclean` waits for the files and the VDB retire. That removal section is taken inside the loop, never inside `unmerge_one_installed`: the replace loop calls the same function while the merge's own section is already open, and the thread-local depth lets a removal section nest inside it without waiting.

## fn open_critical_section
- Fast path: depth > 0 increments it and returns without touching the gate.
- Otherwise wait while `signalled`, then increment `open` and record depth 1. A section that starts after the watcher saw the signal never opens, so the next package touches nothing (#980, Review Focus 2).
- The watcher is the only writer of `signalled` in production; it never resets it, because the process exits.
