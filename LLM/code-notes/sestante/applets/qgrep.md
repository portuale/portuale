# crates/sestante/src/applets/qgrep.rs
`qgrep` (#857, S2; tree and eclasses #879): grep an installed ebuild (`-J`), an ebuild of the tree (the default), or a repository's eclasses (`-E`), and the line filters all three share.

## fn search (#857)
- The pattern is a substring by default, a regular expression with `-e` or `-x` (the regex crate; the original's BRE/ERE differences are not reproduced). Later words are package names, matched exactly. `-I` inverts, `-i` folds case, `-s` skips lines whose first non-blank character is `#`, `-S` skips lines matching a second pattern, `-c -l -L` as in the original, `-A/-B` up to 254 lines with `-` for context and `--` between groups, `-q` drops the label, `-vv` adds the line number, `-N` and `-R` label with the atom.
- Skipped lines are never reported but still serve as context.
- Decision: exit 0 when anything was reported, else 1. The original returns 1 whenever an atom filter skipped any package (a bug, source read), which we do not copy.
- Output equals the host's `qgrep -J` for `-e`, `-vv`, `-N -c`, `-A1 -B1`, `-s -i` (2026-11-29).
- The line number is printed only when the label is, so `-q -vv` prints neither (the original's `qgrep_print_line` guards the number with `label != NULL`, qgrep.c).
- `-L` exits 0 when it printed a file name; the original exits 1 because its status is the last file's result.

## fn search_tree (#879)
- The source is `Tree::ebuilds()`, so an ebuild with no `metadata/md5-cache` entry is searched. The original walks the cache (`tree_open` picks `CACHE_METADATA_MD5`) and never sees it: `qgrep ebuilds` should not hide a file that exists.
- The order is `Tree::ebuilds`' (category, name, version ascending, repository). The original lists the newest version first (`tree_pkg_compar`); ascending is deliberate and matches the other sestante applets that walk the tree.
- Labels: `cat/pn/pf.ebuild`, or `cat/pf` with `-N`, plus `::repository` with `-R` (qgrep.c `qgrep_cache_cb`, `atom_format_r("%[CATEGORY]%[PF]%[REPO]")`).
- A package argument repeats the `-J` matching (`pkgmatch::matches` with `exact = true`) and adds the original's `::repository` test. Only a slot filter reads the cached `SLOT`, so a plain name costs no metadata read.
- All repositories are searched, and the same ebuild in two of them is reported twice under the same file-name label, as the original does.

## fn search_eclasses (#879)
- Every repository's `eclass/` directory, files whose name ends in `.eclass`, sorted by name. The original uses readdir order and a substring test (`strstr(d_name, ".eclass")`, so `foo.eclass.bak` was taken); sorting keeps our output stable, and a real eclass always ends in `.eclass`.
- Labels: `eclass/<file>`, or the name without `.eclass` with `-N` or `-R`; `-R` adds no repository, which the original also does in eclass mode. `-q` drops the label and with it the line number.
- A package argument is the atom's name as a prefix of the file name (`fo` selects `foo.eclass` and `foobar.eclass`), matching the original's `strncmp(d_name, PN, strlen(PN))`.
- A repository without an `eclass/` directory is skipped; any other read error is reported.

## fn mode (#879)
- `-J` and `-E` together are an error, exit 2. The original warns and silently prefers `-J`; naming two sources in one command is a mistake we report instead of guessing.
- Without either flag the tree is searched, with `-E` the eclasses. A missing or unreadable `repos.conf` exits 2; finding no match at all exits 1.
- Verified against the host's `qgrep` 0.97.1 (portage-utils) on the same hand-written tree (2026-12-01): labels, line sets and `-c -l -L -N -R -vv -q -s -A -B` agree, apart from the ordering and the cache rules noted above.
- `-l -vv` still lists a file once while the original lists it once per match with the line number; not covered by this slice.

## `-V`/`--version` (#882)
- Answered with the sestante banner: `<applet> (sestante) <version>` on stdout, exit 0, stderr empty. The wording follows the convention `etc-update`, `dispatch-conf` and `eix` already use (`src/applets/etc_update.rs:59-61`, `src/applets/dispatch_conf.rs:156-162`, `src/applets/eix.rs:191-193`); the shared half is `args::write_version`, called after `-h` and before the unknown-option scan.
- Deliberate difference: portage-utils 0.97.1 prints its own `portage-utils-0.97.1` banner instead (`src/applets.h:150`, `src/main.c:180-204`, host probes 2026-12-03). sestante names itself and its own version rather than impersonating the original. Grounding and pinned rows: `qlist.md` `## -V/--version (all q* applets, #882)` and `crates/sestante/tests/q_version.rs`.
