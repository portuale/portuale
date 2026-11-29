# crates/sestante/src/applets/qxpak.rs

## fn run
Read side of portage-utils `qxpak`: `-l` lists, `-x` extracts (`-d DIR`, `-O`
to stdout), optional member names select. `-v` prints sizes, `-q` silences the
"Could not locate" warning. `--json` prints one object per member.

Deliberate differences from the original:
- `-c` (create) is refused with exit 2, "writes files: not implemented yet".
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
