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
- `-R` and `-U` imply `-I` (host probes, `man qlist`); `-F` and `-c` without `-I` still list files. `-m` without `-t` changes nothing (host: 2181 = 2181).
- Not yet: `-k -t -D`; each prints "is not implemented yet" and exits 2.

## Gap table, slice #879 qlist (2026-12-01)
Source: portage-utils 0.97.1 (`qlist --help`, `man qlist`, host probes against the real VDB). Only `-k -t -U -c -m -F` were assigned; `-D` is not a gap (0.97.1 has no `-D`) and stays in `LATER` for #882 to decide.

- `-U/--umap`: done. Implies `-I`; appends `USE ∩ IUSE` sorted by flag name (`+/-` prefixes in `IUSE` stripped first), missing files mean no flags. With `-v` the disabled flags are listed too, `-`-prefixed. Still appended after a `-F` format. Byte-identical with the host on the real VDB.
- `-c/--columns`: done, `-I` mode only. Line is `CAT PN[-PVR] ` then one trailing-space column per option (`SLOT`, `SUBSLOT`, `REPO`); `-SS` repeats the slot when there is no `/`; `-U` appends ` flags` with a leading space and no trailing one. File listing ignores `-c`.
- `-m/--masks`: done as accepted-and-no-op. It only filters profile-masked matches, which needs `-t`; with `-I` the host filters nothing.
- `-F/--format`: done, `-I` mode only. `%{CATEGORY|PN|PV|PR|PVR|PF|P|SLOT|SUBSLOT|REPO}` expand (`PR` defaults to `r0`, `PVR` to `PV`, `SUBSLOT` to `SLOT` without a `/`); `%{USE}` is `<unset>`; anything else is `<BAD:name>`; an empty `%{}` expands to the category (mirrored upstream quirk). `-F` overrides `-v -S -R -c` but not `-U`. A `%` before any other character is dropped; a trailing `%` or an unclosed `%{` is kept literally — upstream reads past the string end there (`ab%` prints `abb`, `%{PN` prints `N`), deliberately not copied.
- `-k/--binpkgs`, `-t/--tree`: residue. `-k` needs the binpkg database (`PKGDIR`), `-t` the ebuild tree plus profile masks for `-m`; neither source is wired to this applet and both exceed a read-only VDB slice. Still "not implemented yet", exit 2.
- Deliberately unchanged: the `USAGE` line still lists the old flags only (no test pins it; mentions stay out to avoid churn), and `-v` with a file listing still does not add `-> target` arrows to symlinks (pre-existing gap outside this slice).
