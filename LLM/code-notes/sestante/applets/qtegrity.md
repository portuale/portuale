# crates/sestante/src/applets/qtegrity.rs
`qtegrity` check side (#859). The original is about the kernel's IMA, not the VDB: it reads `/sys/kernel/security/ima/ascii_runtime_measurements` (lines `10 <template hash> ima-ng <algo>:<digest> <path>`) and compares each recorded digest of an executable with a store of known-good digests, `/var/db/QTEGRITY_custom` first, then `/var/db/QTEGRITY` (lines `algo:digest file:/path`, the form `-a` writes).

## fn run
- All paths are taken under `--root`. `-a/--add` (writes the custom store) exits 2 "writes files: not implemented yet".
- Deliberate differences from portage-utils 0.97.1: lines are split into fields, not read at fixed column offsets; a known-good digest is looked up by (algorithm, path), so a store entry of another algorithm gives "No digest found"; exit 1 when a digest mismatches or has no known-good value (the original always exits 0), 2 when the measurement list cannot be read (the original prints a warning and exits 0); the "Expected sha algo" message for other algorithms is gone.
- Messages are the original's: "Seems like a kernel process", "Couldn't access recorded file" (`-i` silences), "No digest found for", "Digest didn't match for" with Known-good/Recorded lines, "Success! Digest matched for" (`-s`). Non-executable files are skipped. `--json`: one object per finding with status match, mismatch, no-digest, missing, kernel.
- The host has no IMA (`/sys/kernel/security/ima` is absent), so there was nothing to compare live; tests use a hand-built list.
