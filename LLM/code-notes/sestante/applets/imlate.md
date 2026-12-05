# crates/sestante/src/applets/imlate.rs
gentoolkit's `imlate` (#858). On Portage 3.0.83 the host's copy dies in `get_settings` (`portdbapi` has no `porttree_root`), so the oracle is a scratch patched copy: one `sed` line swaps the dead attribute for `porttrees[0]`, and the copy is never committed (gentoolkit is GPL-2). The captures, the recipe (`PORTDIR` + `PORTAGE_CONFIGROOT`) and the settings caveat are in `LLM/evidence/09.877/imlate-findings.md`; the follow-up slices are plan `09.1009-sestante-imlate-slices.opus.md`.

## fn late
- Per slot, the best version the target arch can see (`-t`; a plain name means stable only, `~name` also testing; masked versions excluded, by `Vis`: the repositories, the profile chain and the user's `package.mask`/`package.unmask`). If MAIN is stable or `-arch` there it is skipped; `-*` without MAIN skipped; `~MAIN` is a "stable candidate" when the ebuild file is at least `--mtime` days old (default 30); no keyword is a "keyword candidate" (shown as `~name`). Dropped when an equal or newer stable version of MAIN exists (any slot when the slot is `0`).
- Defaults follow the owner's manpage: `-m amd64`, `-t x86`, `--mtime 30`. The original defaults to `auto` (the first ACCEPT_KEYWORDS word, and `~` of it); sestante does not read the profile for this any more.
- Roles: the target arch is where a version is already visible; MAIN is where it is late. (The task brief worded it the other way round; the code and the original agree with each other.)
- `-C` is comma separated, spaces trimmed, empty parts dropped; `--category` and `--categories` are the same option. `-M` matches an e-mail equal to or starting with any comma separated part. `--version` prints `imlate (sestante)`.

## fn report
- Deliberate differences: the columns are at least as wide as their headings (the original glues `our version` to the previous column when no row has an installed version); the date line says GMT.
