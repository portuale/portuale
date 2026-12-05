# crates/sestante/src/events.rs

The `file_changed` event for applets that write the portage configuration under the run's root.

## fn install / fn file_changed
- `install` stores `EventSink::from_env()`'s result in one `OnceLock<Option<EventSink>>`; a second call in one process is ignored. `run()` calls it as its first statement, before the stdout/stderr locks and before any thread, because `from_env` removes `PORTUALE_EVENT_FD` with `remove_var` and sets `FD_CLOEXEC` on the descriptor; that is what keeps the variable and the descriptor out of every child. `run_with` never touches the cell, so the applet unit tests and `run_with` callers see no event state and cannot have it stripped from their environment.
- `file_changed` returns before it formats anything when no sink was installed, so a run without the variable builds no event string. The line is `{"ev":"file_changed","path":"<absolute path>"}`, one per completed write, written after the write is visible (for the applets' temp-file + rename writes, after the rename).
- The emitting module decides which files matter: `euse` and `mirrorselect` call it from their one atomic-write helper each, so plan/`--pretend` branches that write nothing emit nothing. `crossdev` writes only the overlay skeleton, never `/etc/portage`; the catalyst applets write inside a chroot, not the live host configuration.
- The sink's `write_line` never fails the applet; a dead channel is not an applet error.
