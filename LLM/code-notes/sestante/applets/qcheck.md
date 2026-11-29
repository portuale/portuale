# crates/sestante/src/applets/qcheck.rs
`qcheck` (#857, S2): every `CONTENTS` line against the file system under `--root`.

## fn check_line (#857)
- Missing file: `AFK` (silenced by `-A`). `obj`: digest by the recorded length, 32 characters MD5, 40 SHA-1, else `UNKNOWN DIGEST`; `-H` skips it. Mtime is compared for `obj` and `sym` when the recorded one is not 0; `-T` skips it. One problem per file, digest first. `-s REGEX` (repeatable) ignores paths; `-vv` lists them as `SKIP`.
- Output equals the host's `qcheck` for the default, `-v`, `-B` and `-s -vv` (2026-11-29). Exit 0 when everything is good or nothing matched, 1 otherwise.
- Never writes: `-u` is refused (exit 2). `-P` (CONFIG_PROTECT) and `-p` (prelink) need the configuration layer (#860).
- The elfscan port planned for this slice is not needed: nothing in these three applets reads ELF headers.
