# crates/sestante/src/applets/equery/which.rs
gentoolkit 0.8.2 `equery which`: the path of the best visible ebuild for a package.
## fn run
- Prints the path of the best visible ebuild of each package the query names: the highest version that is not hard-masked and whose `KEYWORDS` are accepted (`vis.rs`). `-m` takes the highest version whatever its visibility. `-e` also prints the ebuild file.
- Exit 1 at the first query nothing matches (`!!! No packages matching`), as the original does.

## Intentional differences from gentoolkit 0.8.2
- A name that matches several packages (`openssh` is `net-misc/openssh` and `virtual/openssh`) prints one path per package; the original prints the highest version of all of them, which is arbitrary across packages.
- Visibility is the keyword rule plus `package.mask` and `package.unmask` (repository, profile chain, user) and `package.accept_keywords`; license masks and `package.env` are not looked at.
- `--json` gives `{cpv, repo, path}`.
