# crates/sestante/src/applets/equery/meta.rs
gentoolkit 0.8.2 `equery meta`: what `metadata.xml` and the cache say about a tree package.
## fn run
- One report per matching package: header ` * cat/pn [repo]` (verbose only), `Maintainer:`, `Upstream:`, `Homepage:`, `Location:`, one `Keywords:` line per matching version, `License:`. With one of `-m -U -k -l -d -u -S -x` only that part, without labels. `-H` is accepted and ignored (the original accepts it and does nothing); `-r` reverses the version order. The best version (highest visible, else highest) supplies homepage and license.
- `-S` prints one `fullversion:slot: cc,cc` line per version: the unstable `~arch` keywords mapped through the static arch→mail table (`STABLE_CC`, from the original's `STABLEREQ_arches`). No bug data is needed.
- Keywords per version are the ones no newer version of the same slot already has; a stable word also covers its `~` form, arch masks (`-x`) always stay. Order inside a line: arch masks, stable, testing.
- An empty maintainer, upstream, flag or license list prints `None specified`.

## Intentional differences from gentoolkit 0.8.2
- A remote id is printed as `id (type)`; the original expands known types to a site URL from a table.
- Long text is not re-wrapped: the long description is one line per paragraph.
- Every package a name matches gets a report; the original shows only its best match.

## fn report_json
- `--json` is sestante's own mode, not a gentoolkit option: gentoolkit 0.8.2 `equery/meta.py:527-534` has no `--json` (checked in the #883 report). One object per package; no header or blank separator.
- The default report reuses the sibling `epkginfo` object (`crates/sestante/src/applets/epkginfo.rs:308-361`): `package`, `maintainers`, `remote_ids`, `homepage`, `description`, `license`, `location`, `versions:[{version,slot,keywords}]`. Values come from `meta`'s own readers so the `-k` text and JSON agree; `maintainers` is the package's own e-mails (upstream entries are the `-U` part), and `description` is the cache's short `DESCRIPTION`.
- A part flag keeps `package` plus only its fields: `-m` maintainers, `-U` remote_ids+homepage, `-d` description, `-l` license, `-k` versions, `-u` use_flags, `-x` xml, `-S` stablereq.
- `-x` decision: the raw `metadata.xml` is one JSON string in `xml`, the same bytes the text form writes.
- `-S` decision: `stablereq:[{version,slot,ccs}]`, one entry per version, the same `stablereq_ccs` list the text joins with commas.
- `-u` decision: `use_flags:[{name,description}]` from the package's `metadata.xml`; `epkginfo`'s object has no use-flag field.
- The `epkginfo` object does not carry the upstream maintainer/changelog/docs/bugs-to lines, so `-U --json` has `remote_ids` and `homepage` only.
