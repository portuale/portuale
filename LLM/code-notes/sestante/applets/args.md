# crates/sestante/src/applets/args.rs
The small option scanner the applets share: clustered short flags, long flags, values, and the shared `-V`/`--version` version banner.

## fn parse / struct Parsed
- `parse(args, with_value)` scans before the applet's own work. It keeps a short flag by its letter and a long one without the dashes, in typed order, with repeats (`-SS` gives two `S`). A short flag in `with_value` takes the rest of its cluster (`-Fx%y`) or the next argument; a long one takes `--name=value` or the next argument. `--` ends option scanning; the token itself is dropped, so what follows is positional even when it starts with `-`.
- The user-visible grammar is the GNU `getopt_long` shape the portage-utils applets use (`applets.h:127-147`; `GETOPT_LONG` at `main.h:116`), reimplemented without libc getopt. Sestante's own rule is that a usage error exits 2 (plan `09.857-sestante-multicall.opus.md` §2).
- `Parsed::count`/`has` answer by any of a set of names; `value` returns the last value; `unknown` returns the first option outside a `known` list, spelled as typed (`-z`, `--bogus`).
- Unit test: `combined_shorts_repeat_and_values_attach` also checks that `-F`/`--format` takes the attached, then the following, value, and that `--` makes `-q` positional.

## fn write_version / Parsed::version_requested
- `-V`/`--version` is answered by every q* applet with `<applet> (sestante) <version>` on stdout and exit 0, the form `etc-update`, `dispatch-conf` and `eix` already use (`etc_update.rs:59-61`, `dispatch_conf.rs:156-162`, `eix.rs:191-193`). The original prints its own `portage-utils` banner and exits 0 (`applets.h:127-128,150`; `main.c:180-204`); sestante names itself instead of impersonating it.
- `version_requested` looks at parsed options, so `-Vq` is a request but `qlist -F -V` is a format value. Each applet calls `write_version` after its `-h` block, before the unknown-option scan; the full record is `qlist.md` `## -V/--version (all q* applets, #882)` and `crates/sestante/tests/q_version.rs`.
- Unit test: `missing_value_and_unknown_flag` checks the missing-value error and the first-unknown answer.
