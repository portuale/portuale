# crates/sestante/src/applets/eixprofile.rs
The small amount of profile and mask-file reading the eix applets need.

## fn chain
`<root>/etc/portage/make.profile` (or `etc/make.profile`), then its `parent` lines, parents first. The walk is `portage_profile::profile_dirs`, the one `resolve_config` uses (backlog #1149), so `:path` (same repository), `repo:path`, `layout.conf`/`repos.conf` aliases and the `profile-formats = portage-2` gate behave as for `emerge`. The own walk it replaced handled `repo:path` by name only and dropped a parent it could not resolve without a word; now that is an error, which `eix`, `eix-update` and catalyst report, and `profile` appends to its `ARCH` message (on `/` it still falls back to the build architecture, so `profile set` can repair a broken link). A dangling or absent `make.profile` is still an empty chain. `profile` keeps its own repository list (locations below `ROOT`), so its aliases come from each `layout.conf` only (`portage_repo::layout_aliases`); `repos.conf` `aliases` are not seen there (`find_repos` on the config root would drop and warn about those locations).

## fn variable
Last profile that sets a plain variable wins (`ARCH`). Parses `KEY="..."` assignments, quoted values may span lines; no shell expansion.

## fn mask_entries
Each atom with the comment block above it: the lines directly above the atom, `#` and leading blanks removed, a real blank line ends the block (a header comment separated by a blank line is not a reason). `eix -l` prints these under a masked version.
