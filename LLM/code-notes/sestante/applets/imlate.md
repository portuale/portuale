# crates/sestante/src/applets/imlate.rs
gentoolkit's `imlate` (#858). The host's copy crashes without a Portage settings object, so the behaviour comes from the source only; no host comparison was possible.

## fn late
- Per slot, the best version the target arch can see (`-t`; default `~MAIN`, so stable or testing; a plain name means stable only; masked versions excluded). If MAIN is stable or `-arch` there it is skipped; `-*` without MAIN skipped; `~MAIN` is a "stable candidate" when the ebuild file is at least `--mtime` days old (default 30); no keyword is a "keyword candidate" (shown as `~name`). Dropped when an equal or newer stable version of MAIN exists (any slot when the slot is `0`).
- `MAIN` defaults to the profile architecture (`system_arch`), `-m` overrides.

## fn report
- Deliberate differences: the columns are at least as wide as their headings (the original glues `our version` to the previous column when no row has an installed version); the date line says GMT.
