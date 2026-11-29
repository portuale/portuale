# crates/portage-binpkg/src/xpak_write.rs

## fn xpak_segment
The write half of `parse_xpak_members`: `XPAKPACK be32(index len) be32(data len) index data XPAKSTOP`, index records `be32(name len) name be32(data pos) be32(size)`, members in the order given. It is Portage's `xpak_mem` (lib/portage/xpak.py) and the one copy: `portuale::helpers::xpak::xpak_mem` delegates to it, and `sestante` `qxpak -c` uses it.

## fn join_tbz2
`tarball | segment | be32(segment len) | "STOP"`, the layout `recompose_mem` produces; used by `qtbz2 -j`.
