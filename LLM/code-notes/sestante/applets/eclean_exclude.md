# crates/sestante/src/applets/eclean_exclude.rs
Exclude files of `eclean-dist`/`eclean-pkg` (#1141). Oracle: gentoolkit `eclean/exclude.py` `parseExcludeFile`,
`cli.py` `main` (default path), `search.py` `_check_excludes`, and `man eclean` "EXCLUSION FILES".

## fn load
gentoolkit: `${EPREFIX}/etc/eclean/{distfiles,packages}.exclude` when `-e` is absent and it is a file;
`-e` replaces it (`-e /dev/null` ignores it). Here the default is below `--root`, like the rest of the
applet's config. A default path that exists but cannot be read (directory, dangling link, permission)
is an error, where gentoolkit would skip a non-file.

## fn add
gentoolkit order: category (`word-word`, optional `/*`, must be in `settings.categories`), `!cp`, `cp`,
else a filename regex (`re.match`, so anchored at the start; an invalid regex is escaped to a literal).
Where gentoolkit would accept a line that protects nothing, this refuses: versions, slots and wildcards
with `/`, a non-category `word-word`, `!` before a non-package, a file line in `packages.exclude`
(ignored there by `findPackages`), a regex this engine cannot compile. Wider than gentoolkit: any listed
category is accepted, hyphenated or not (`virtual`), and `+`/`.` in names follow PMS.

## fn protects_file
gentoolkit splits a file name with `FILENAME_RE` and compares the package name (`_check_excludes`); a
prefix followed by `-_.` or a digit is a superset of those splits, so it only keeps more. This is what
protects files of versions that left the tree. gentoolkit's removal of anti-packages from the name set
is a no-op (it compares a `cp` to a name); here `!cp` really drops the name.
