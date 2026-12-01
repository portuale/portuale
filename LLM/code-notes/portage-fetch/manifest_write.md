# crates/portage-fetch/src/manifest_write.rs
Shared Manifest writer (#863 S5): hashing, line format, sorted render, atomic write.

## module
- Byte format is Portage's (`manifest.py:91-95` `Manifest2Entry.__str__`, `:258-260` sort, `:300-346` write): hash names sorted after `size`, entries sorted `AUX < DIST < EBUILD < MISC`, one `\n` per line, no write when the bytes are unchanged.
- sestante's `gemato/create.rs` has a private copy of the same pieces; switching it over is a filed residue.
