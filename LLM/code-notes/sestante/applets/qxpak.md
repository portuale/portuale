# crates/sestante/src/applets/qxpak.rs
portage-utils `qxpak`: list or extract xpak members (also from a gpkg's metadata), or create a bare xpak (`-c`).
## fn run
Read side of portage-utils `qxpak`: `-l` lists, `-x` extracts (`-d DIR`, `-O`
to stdout), optional member names select. `-v` prints sizes, `-q` silences the
"Could not locate" warning. `--json` prints one object per member.

Deliberate differences from the original:
- `-c OUT PATH...` creates a bare xpak: a file is one member named after it, a directory contributes its plain non-hidden files in name order (the original uses locale order); an unreadable path is skipped with a warning; `-d DIR` is the base for the inputs, as in the original. Only OUT is written (overwritten if present; a symlink OUT is refused). The segment comes from `portage_binpkg::xpak_segment`, shared with portuale's own xpak writer. The original has no join or append form here; joining a tarball is `qtbz2 -j`.
- gpkg input (`.gpkg.tar`, its `metadata.tar` members) is read too; the
  original reads xpak only. This is an extension.
- `-vv` offsets are not printed (the library does not expose them).
- A named member that is missing gives exit 1 (the original exits 0).
- Extraction errors (unwritable file) exit 2; the original skips silently.
- Extraction refuses member names that could leave the destination (`/`,
  `..`, empty) and refuses to write through an existing symlink.
- Members are listed in archive order, as the original does.

## fn read_members
Order tried: tbz2 trailer (`XPAKSTOP` + length + `STOP`), bare xpak
(`XPAKPACK` header), then gpkg.

## `-V`/`--version` (#882)
- Answered with the sestante banner: `<applet> (sestante) <version>` on stdout, exit 0, stderr empty. The wording follows the convention `etc-update`, `dispatch-conf` and `eix` already use (`src/applets/etc_update.rs:59-61`, `src/applets/dispatch_conf.rs:156-162`, `src/applets/eix.rs:191-193`); the shared half is `args::write_version`, called after `-h` and before the unknown-option scan.
- Deliberate difference: portage-utils 0.97.1 prints its own `portage-utils-0.97.1` banner instead (`src/applets.h:150`, `src/main.c:180-204`, host probes 2026-12-03). sestante names itself and its own version rather than impersonating the original. Grounding and pinned rows: `qlist.md` `## -V/--version (all q* applets, #882)` and `crates/sestante/tests/q_version.rs`.
