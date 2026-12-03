# crates/sestante/src/applets/quse.rs
`quse -I` (#857, S1): installed packages whose `IUSE` has a flag.

## fn search (#857)
- Prints `cat/pn: <the whole IUSE>`; the flag is compared without its `+`/`-` default marker. `-e` exact, otherwise a **substring** (the original: a regular expression; same decision as `qlist`, owner 2026-11-29). `-p ATOM` restricts to the packages that atom names, exactly (source read: the original also uses an atom there). `-R` appends `::repo`, `-v` uses `cat/pf`.
- Byte-identical to the host's `quse -I` for `-e readline`, `-v`, `-R`, `-p sys-apps`, `-p sys-apps/sed`, an unknown flag (2026-11-29).
- Without `-I` the original searches the tree's ebuilds, and `-a -L -D` read profile descriptions; those need the repository layer (#858) and answer "not implemented yet", exit 2.

## #879 quse slice (2026-12-01): tree, `-a`, `-L`, `-D`, `-F`
- Gap table against portage-utils 0.97.1 (`quse.c`, `libq/atom.c`
  `atom_format_r`; host `quse` probes as ground truth): every gap is closed.
  No `-I`: one row per matching ebuild, newest version first (the original's
  `tree_pkg_compar` sorts categories/names ascending, versions descending;
  no collapsing of same-`cp` rows). `-a`: every ebuild (every installed
  package with `-I`), query ignored, `LICENSE` rows with `-L`. `-L` matches
  `LICENSE` instead of `IUSE`; `-e` compares whitespace-separated tokens.
  `-F`: the `atom_format` language (`%[X]`/part-or-nothing, `%{X}`/part-or-
  `<unset>`, prefix names, `<BAD:X>`, `%[REPO]`/`%[SLOT]`/`%[SUBSLOT]`
  separators only when directly adjacent to another `%[...]`). `-D` without
  `-p`: `global[flag]`, `cp[flag]`, `STEM[flag]` lines from `use.desc`,
  `use.local.desc`, `profiles/desc` in file order. `-D -p`: the package's
  `IUSE` with markers, one padded `  flag  description` row each, `*` for
  enabled installed flags, `<no description found>` fallback; lookup order
  `use.local.desc`, `use.desc`, `profiles/desc`, in the package's own
  repository. `-D -L -p` prints `cp: LICENSE` (`-D` ignored). `-q` prints
  names only and wins over `-D -p` (header only). No flag at all prints the
  usage to stderr, exit 1. Nothing matching is exit 1 everywhere.
- 65 host-vs-sestante differential probes on a hand-made fixture root are
  byte-identical (`PORTAGE_CONFIGROOT`/`PORTDIR`/`ROOT` pointed at the
  fixture), plus `tests/quse.rs` (17 tests) and three `expand`/`flag`/
  `split_rev` unit tests. `tests/applets.rs` untouched: its `quse nls`
  case still expects exit 2, which the tree path keeps when no repository
  is configured.
- Deliberate deviations (all pinned or noted): non-exact matching is a
  substring, not a regex (owner decision carried over from #857); no
  terminal colours (pipes show none either way); `profiles/desc` files read
  in sorted filename order (the original uses readdir order); a trailing
  bare `%` in `-F` is dropped and an unterminated `%[CAT` keeps `[CAT`
  (the host prints garbage/`AT` there); `-D` with no query prints the
  one-line usage, not the full help, to stderr; `--json` shapes are
  sestante's own (`cpv`/`repo`/`iuse`; `scope`/`package`/`flag`/
  `description`; `package`/`flag`/`marker`/`enabled`/`description`).
- Duplicated, do-not-unify-yet: `load_descs`/`split_desc` re-read
  `use.local.desc` (and `use.desc`, `profiles/desc`) file-by-file instead
  of reusing `useflags::{global_descs, local_descs}`, because the original
  never consults `metadata.xml` and prints in file order. If agent euse
  (#874, owns `useflags.rs`) adds a shared file-order reader, `lookup_flag`
  and `describe_flags` should switch to it. `expand` duplicates the
  `format.rs` idea with the `connected` separator rule, which `format.rs`
  lacks; unifying would change every other `-F` applet, so it stays local.

## fn expand (#879)
- `%[X]` placeholder, `%{X}` brace form, per `atom_format_r`: `connected`
  is recomputed at each `%` (no literal text right before it), `CATEGORY`
  looks one char ahead for `%`, `{` never connects. Prefix names win in
  keyword order (`P` before `PN` before `PV`...). `PR` is `r0` under braces
  when the version is unrevised.

## fn lookup_flag (#879)
- Exact flag match in `use.local.desc` for `(package, flag)`, then
  `use.desc`, then `profiles/desc` lines or `stem_flag` compounds; only the
  package's own repository is consulted (its name, else every repository).

## `-V`/`--version` (#882)
- Answered with the sestante banner: `<applet> (sestante) <version>` on stdout, exit 0, stderr empty. The wording follows the convention `etc-update`, `dispatch-conf` and `eix` already use (`src/applets/etc_update.rs:59-61`, `src/applets/dispatch_conf.rs:156-162`, `src/applets/eix.rs:191-193`); the shared half is `args::write_version`, called after `-h` and before the unknown-option scan.
- Deliberate difference: portage-utils 0.97.1 prints its own `portage-utils-0.97.1` banner instead (`src/applets.h:150`, `src/main.c:180-204`, host probes 2026-12-03). sestante names itself and its own version rather than impersonating the original. Grounding and pinned rows: `qlist.md` `## -V/--version (all q* applets, #882)` and `crates/sestante/tests/q_version.rs`.
