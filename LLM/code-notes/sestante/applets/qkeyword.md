# crates/sestante/src/applets/qkeyword.rs
`qkeyword` over the repositories (#858). One action per run, versions walked newest first per package; the first hit settles a package.

## fn walk
- `-a` stable or testing on ARCH; `-n` not keyworded there while another arch is; `-i` `~ARCH` while some arch is stable; `-S`/`-T` newest stable/testing (skipping versions `package.mask` (repositories, profiles, user) hides; `-v` says so); `-t` the newest keyworded version is only `~ARCH`; `-d` the newest version lacks ARCH, others have it, and an older version had it. Logic read from the original's C, rewritten.
- Rows are `cat/pf +arch ~arch ... ` with the trailing space the original prints.

## fn Stats::print
- Table as the original, except the architecture column is at least 12 wide (the host's header overflows by one) and the `Completed in ...` line is left out so the output is deterministic. Counts differ from the host only by the overlay.

## fn wanted
- Deliberate differences: `-c` alone lists the whole category (the host prints nothing without `-p`); `-m` keeps a package when any maintainer matches (the host needs the first maintainer to match, apparently a bug); exit 1 when nothing printed. `ARCH` comes from the argument or the profile (`system_arch`).

## `-V`/`--version` (#882)
- Answered with the sestante banner: `<applet> (sestante) <version>` on stdout, exit 0, stderr empty. The wording follows the convention `etc-update`, `dispatch-conf` and `eix` already use (`src/applets/etc_update.rs:59-61`, `src/applets/dispatch_conf.rs:156-162`, `src/applets/eix.rs:191-193`); the shared half is `args::write_version`, called after `-h` and before the unknown-option scan.
- Deliberate difference: portage-utils 0.97.1 prints its own `portage-utils-0.97.1` banner instead (`src/applets.h:150`, `src/main.c:180-204`, host probes 2026-12-03). sestante names itself and its own version rather than impersonating the original. Grounding and pinned rows: `qlist.md` `## -V/--version (all q* applets, #882)` and `crates/sestante/tests/q_version.rs`.
