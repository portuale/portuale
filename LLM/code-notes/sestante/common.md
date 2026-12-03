# crates/sestante/src/common.rs
The options every applet shares, taken off the command line before the applet sees it (#857, plan `09.857-sestante-multicall.opus.md` §1.3 and §2).

## enum Output
- `Text` is the original tool's text; `Json` is JSON Lines, one object per result row. `--json` is sestante's own option, not one of portage-utils or gentoolkit (plan §1.3); each applet's note defines its row shape.

## enum VdbSpec
- `Files` reads `<root>/var/db/pkg`; `Sqlite(PATH)` and `Redb(PATH)` open the corresponding `portage-vdb` backend read-only. The actual open belongs to `ctx::ReadDb` (`ctx.md`). `--vdb` is sestante's own (plan §1.3).

## struct Common
- Carries `vdb`, `host`, `output` and `root` from the front end to the applet. `host` is normally filled by `host::strip` before `split` runs; `split` also understands `--host` for direct callers (`lib.md`, `host.md`).

## fn split
- Consumes `--json`, `--host VALUE`, `--root VALUE` and `--vdb VALUE`, in the separate and `--name=value` spellings; everything else goes back to the applet in order. `--` stops the scan and is passed on with the rest, so the applet's own `args::parse` sees it.
- `--root` defaults to `$ROOT`, else `/`. That follows portage-utils (`applets.h:127-147`, `main.c:782`); the other three options are sestante's own (plan §1.3).
- A repeated option keeps its last value; a missing value is an error. Applets must not define a flag with one of these names (plan §1.3).
- Unit tests: `shared_options_are_removed_and_the_rest_kept_in_order`, `after_double_dash_nothing_is_taken`, `bad_values_are_refused`.

## fn parse_vdb
- Accepts exactly `files`, `sqlite:PATH` or `redb:PATH`; an empty path or an unknown backend is refused with the three expected forms. Equal answers from the three backends are pinned by `crates/sestante/tests/applets.rs` (`every_backend_gives_the_same_answers`, `the_new_applets_agree_on_every_backend`, `the_s2_applets_agree_on_every_backend`).
