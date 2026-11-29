# crates/sestante/src/applets/qlist.rs
`qlist`, the first applet that reads the installed-package database (#857, plan `LLM/09.857-sestante-multicall.opus.md`, S0).

## fn matches (#857)
- Owner decision 2026-11-29: a name without a version is a **substring** of `category/name`, like portage-utils, and `-e` makes it exact (`cat/pn` or `pn`). An atom with an operator is matched by `portage_dep::match_from_list` (PMS), a glob by `extended_cp_match`, a versioned name by equal version and revision. A `:slot` must equal the slot part of `SLOT`.
- portage-utils 0.x matches a non-exact name as a **regular expression** (host probe 2026-11-29: `qlist -I 'sed*'` lists everything with `se`, `qlist -I '*sed'` prints `invalid regexp` once per package, `sed-4` finds `sys-apps/sed`). Not copied: the regex quirk and the repeated error. Our `*` is a glob. Record in `LLM/portage-quirks.md` if it matters to a user.
- `qlist -e sed-4` finds nothing here (version must be equal); the original finds `sed-4.10-r1`.

## fn write_files (#857)
- Default listing is objects, symlinks and the rest, **not directories**; `-d` lists directories with a trailing `/`; `-o`/`-s` select objects/symlinks. `/usr/lib/debug` and `/usr/src/debug` are hidden unless `--showdebug`. All three were found by diffing against the host's `qlist` on the real VDB (2026-11-29): `-e sys-apps/sed`, `-d`, `-o`, `-s`, `--showdebug` and glibc are byte-identical.
- `-v` with a package does **not** print the `cpv CONTENTS:` header the original prints; that line breaks pipelines and is a quirk.

## fn run (#857)
- Order: entries are sorted by `(category, pf)` in byte order, deterministic and the same on every backend. The original follows directory order (`dev-libs/cJSON` lands elsewhere); the sets are equal for `-I`, `-Iv`, `-ISR`.
- Exit 0 something listed, 1 nothing matched or no arguments (as the original), 2 a usage or I/O error (the original uses 1 for an unknown option; deliberate difference, plan §2).
- Not yet: `-k -t -U -c -m -F -D`; each prints "is not implemented yet" and exits 2.
