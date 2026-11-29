# crates/sestante/src/applets/eixprofile.rs
The small amount of profile and mask-file reading the eix applets need.

## fn chain
`<root>/etc/portage/make.profile` (or `etc/make.profile`), then its `parent` lines, parents first; `repo:path` parents resolve through `repos.conf`. Does not use `portage-profile` (not a dependency of sestante).

## fn variable
Last profile that sets a plain variable wins (`ARCH`). Parses `KEY="..."` assignments, quoted values may span lines; no shell expansion.

## fn mask_entries
Each atom with the comment block above it: the lines directly above the atom, `#` and leading blanks removed, a real blank line ends the block (a header comment separated by a blank line is not a reason). `eix -l` prints these under a masked version.
