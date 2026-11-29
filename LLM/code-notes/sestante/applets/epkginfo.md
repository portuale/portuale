# crates/sestante/src/applets/epkginfo.rs
`epkginfo` is gentoolkit's `equery meta` (#858). Compared with the host on four packages and every option: identical except the points below.

## fn info
- Default view: Maintainer, Upstream (+ Homepage), Location, Keywords per version, License; any of `-m -U -k -d -u -l -x` selects only those parts, unlabelled. Best version = newest with a keyword.
- Deliberate differences: Remote-IDs print `id (type)` without expanding the type to a site URL (that needs a table of sites; a plain id is honest and short); no line wrapping; several packages get a ` * cat/pn` heading; no match prints `no packages matching 'x'` and exits 1 (the host warns and exits 0). `-S` (STABLEREQ) needs the bug tracker data: not implemented. Global USE flag descriptions (`use.desc`) are not shown by `-u`, only the package's `metadata.xml` flags.

## fn keyword_rows
- Keywords a newer version of the same slot already lists are left out (a stable `arch` also hides `~arch`), computed from the newest shown version, so `-r` changes the result exactly as in gentoolkit. Sorted by the architecture part of the word, `~arch` after plain ones.
