# crates/sestante/src/lib.rs
The multicall front end: choose the applet, take off the shared options and the remote host, run it (#857, plan `09.857-sestante-multicall.opus.md` §1.1 and §2).

## const EXIT_ERROR
- `2`, the exit status for a usage error or an unreadable database. Exit 1 is left to the applet for "nothing matched"; the plan's §2 exit-code rule is the source.

## fn run / fn run_with
- `run` first takes the inherited event descriptor (`events::install(portage_util::EventSink::from_env())`), then locks stdout and stderr and delegates to `run_with`, which takes the streams as arguments so tests can capture them. The descriptor is taken before any thread exists because `from_env` removes the variable and marks the descriptor close-on-exec; `run_with` is deliberately left alone, so a test that calls it twice in one process never installs a sink (`events.md`).
- The applet name comes from the basename of `argv[0]` when it is in the applet table (a symlink or hardlink named `qlist`, `equery`, …); otherwise the first argument is the name. With no name at all, the usage text goes to stderr and the exit status is `EXIT_ERROR`.
- An unknown name writes `sestante: unknown applet "NAME"` plus the applet list and exits `EXIT_ERROR`.
- `--host` is taken off by `host::strip` before the shared options; when present, `host::run` sends the whole remaining command line to the remote `sestante` and returns its status (`host.md`). The shared options are not parsed locally in that case.
- Otherwise `common::split` removes `--vdb`, `--host`, `--json` and `--root`, and the applet's `run` gets `Common` plus the rest (`common.md`).
- The symlink case is pinned by `crates/sestante/tests/applets.rs::a_symlink_name_selects_the_applet`; the split and read-only paths by the same file's backend and missing-database tests.
- #1471: `run` sets umask 022 for every applet but `qpkg`, as Portage's tools do; portage-utils' `qpkg` leaves the umask alone, and a strict caller keeps the package directory and index private. `run_with` does not set it: tests call it from threads and the umask is process-wide.
