# crates/sestante/src/applets/qtbz2.rs
portage-utils `qtbz2`: split a `.tbz2` into `tar.bz2` and xpak, or join them (`-j`).
## fn run
Read side of portage-utils `qtbz2`: split a `.tbz2` into `tar.bz2` and xpak
(`-s`, `-t` tar only, `-x` xpak only, `-d DIR`, `-O` to stdout, names as in
the original: derived from the input, or given as arguments 2 and 3).

Deliberate differences:
- `-j` (join), also autodetected from a `.tar.bz2` name, writes `tar.bz2 | xpak | be32(len) | STOP` through `portage_binpkg::join_tbz2`. Names default to the tarball's stem plus `.xpak` / `.tbz2`; inputs and output are taken below `-d DIR` (the original reads inputs there but writes the output in the current directory). Only the output is written; it may not be one of the inputs or a symlink. A non-xpak second input warns, as in the original. `--json` prints one `tbz2` part object.
- Derived output names must be one plain file name; a name the user types
  is theirs, as in the original.
- Failures (invalid tbz2, unwritable output) exit 2 with a message; the
  original warns and still exits 0.
- `-v` prints exact byte sizes, not the human-readable form.
- gpkg is not accepted: a gpkg has no tar.bz2/xpak halves.

## fn split
Layout: `tar.bz2 | xpak | be32(xpak length) | "STOP"`.

## fn join
See the first bullet of the differences above.

## `-V`/`--version` (#882)
- Answered with the sestante banner: `<applet> (sestante) <version>` on stdout, exit 0, stderr empty. The wording follows the convention `etc-update`, `dispatch-conf` and `eix` already use (`src/applets/etc_update.rs:59-61`, `src/applets/dispatch_conf.rs:156-162`, `src/applets/eix.rs:191-193`); the shared half is `args::write_version`, called after `-h` and before the unknown-option scan.
- Deliberate difference: portage-utils 0.97.1 prints its own `portage-utils-0.97.1` banner instead (`src/applets.h:150`, `src/main.c:180-204`, host probes 2026-12-03). sestante names itself and its own version rather than impersonating the original. Grounding and pinned rows: `qlist.md` `## -V/--version (all q* applets, #882)` and `crates/sestante/tests/q_version.rs`.
