# crates/sestante/src/applets/qkeyword.rs
`qkeyword` over the repositories (#858). One action per run, versions walked newest first per package; the first hit settles a package.

## fn walk
- `-a` stable or testing on ARCH; `-n` not keyworded there while another arch is; `-i` `~ARCH` while some arch is stable; `-S`/`-T` newest stable/testing (skipping versions `package.mask` (repositories, profiles, user) hides; `-v` says so); `-t` the newest keyworded version is only `~ARCH`; `-d` the newest version lacks ARCH, others have it, and an older version had it. Logic read from the original's C, rewritten.
- Rows are `cat/pf +arch ~arch ... ` with the trailing space the original prints.

## fn Stats::print
- Table as the original, except the architecture column is at least 12 wide (the host's header overflows by one) and the `Completed in ...` line is left out so the output is deterministic. Counts differ from the host only by the overlay.

## fn wanted
- Deliberate differences: `-c` alone lists the whole category (the host prints nothing without `-p`); `-m` keeps a package when any maintainer matches (the host needs the first maintainer to match, apparently a bug); exit 1 when nothing printed. `ARCH` comes from the argument or the profile (`system_arch`).
