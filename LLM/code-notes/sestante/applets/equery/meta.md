# crates/sestante/src/applets/equery/meta.rs

## fn run
- One report per matching package: header ` * cat/pn [repo]` (verbose only), `Maintainer:`, `Upstream:`, `Homepage:`, `Location:`, one `Keywords:` line per matching version, `License:`. With one of `-m -U -k -l -d -u -S -x` only that part, without labels. `-H` is accepted and ignored (the original accepts it and does nothing); `-r` reverses the version order. The best version (highest visible, else highest) supplies homepage and license.
- `-S` prints one `fullversion:slot: cc,cc` line per version: the unstable `~arch` keywords mapped through the static arch→mail table (`STABLE_CC`, from the original's `STABLEREQ_arches`). No bug data is needed.
- Keywords per version are the ones no newer version of the same slot already has; a stable word also covers its `~` form, arch masks (`-x`) always stay. Order inside a line: arch masks, stable, testing.
- An empty maintainer, upstream, flag or license list prints `None specified`.

## Intentional differences from gentoolkit 0.8.2
- A remote id is printed as `id (type)`; the original expands known types to a site URL from a table.
- Long text is not re-wrapped: the long description is one line per paragraph.
- Every package a name matches gets a report; the original shows only its best match.
- `--json` is refused.
