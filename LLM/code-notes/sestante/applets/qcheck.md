# crates/sestante/src/applets/qcheck.rs
`qcheck` (#857, S2): every `CONTENTS` line against the file system under `--root`.

## fn check_line (#857)
- Missing file: `AFK` (silenced by `-A`). `obj`: digest by the recorded length, 32 characters MD5, 40 SHA-1, else `UNKNOWN DIGEST`; `-H` skips it. Mtime is compared for `obj` and `sym` when the recorded one is not 0; `-T` skips it. One problem per file, digest first. `-s REGEX` (repeatable) ignores paths; `-vv` lists them as `SKIP`.
- Output equals the host's `qcheck` for the default, `-v`, `-B` and `-s -vv` (2026-11-29). Exit 0 when everything is good or nothing matched, 1 otherwise.
- Never writes: `-u` is refused (exit 2). `-P` (CONFIG_PROTECT) and `-p` (prelink) need the configuration layer (#860).
- The elfscan port planned for this slice is not needed: nothing in these three applets reads ELF headers.

## slice qcheck -P -p (#879)
- `-P`/`--skip-protected` skips `CONTENTS` paths under `$CONFIG_PROTECT` (default `/etc`; `$CONFIG_PROTECT_MASK` reinstates), counted as ignored with `-vv` `SKIP <path>: protected via <entry>`; the skip runs before the existence check so a missing protected file is not `AFK`. Lists come from `cfgprotect`'s `protect_dirs(&[])`/`mask_dirs(&[])` and match by prefix like the original. No EPREFIX stripping: sestante does not model EPREFIX.
- Source: portage-utils 0.97.1 `qcheck.c` (`qcheck_cb`), `main.c` (`CONFIG_PROTECT` default).
- `-p`/`--prelink` pipes ELF `ET_EXEC`/`ET_DYN` files through `prelink --undo --undo-output=- /dev/stdin` before hashing; non-ELF files and a missing or failing `prelink` hash plainly (the original gates the flag on `prelink_available()` and falls back to `cat`). `prelink` stderr is discarded, where the original lets it print. Source: portage-utils 0.97.1 `libq/prelink.c`.
- Read-only: nothing writes `CONTENTS`. `-u` stays refused (exit 2): `qcheck.c` rewrites each package's `CONTENTS` through a temp file when `qc_update` is set, a write out of scope for this slice; registered as residue.
- `digest()` keeps its signature for `equery/check.rs`; the streaming body moved to `hash_stream`, in-memory bytes to `hash_bytes`, prelink undo to `digest_undo`.

## `-V`/`--version` (#882)
- Answered with the sestante banner: `<applet> (sestante) <version>` on stdout, exit 0, stderr empty. The wording follows the convention `etc-update`, `dispatch-conf` and `eix` already use (`src/applets/etc_update.rs:59-61`, `src/applets/dispatch_conf.rs:156-162`, `src/applets/eix.rs:191-193`); the shared half is `args::write_version`, called after `-h` and before the unknown-option scan.
- Deliberate difference: portage-utils 0.97.1 prints its own `portage-utils-0.97.1` banner instead (`src/applets.h:150`, `src/main.c:180-204`, host probes 2026-12-03). sestante names itself and its own version rather than impersonating the original. Grounding and pinned rows: `qlist.md` `## -V/--version (all q* applets, #882)` and `crates/sestante/tests/q_version.rs`.
