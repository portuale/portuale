# crates/portuale-agent/src/meta.rs
The per-job `meta.json` and `status.json` files.

## struct JobMeta / struct Resize / fn save
- `rows`/`cols` are the size the job started at, so `info` reports `resizes.last()` instead: a client that resized the terminal asked for the current size, while a replay must start from the original one.
- `resizes` carries `at_byte` counted on the emulator, in the order the client asked. A record that holds one is saved as format 2; a record without one keeps format 1, so an older agent marks only the resized jobs as newer instead of replaying them at the wrong width.
- `save` sets `format_version` from the contents rather than trusting the field, so no path writes a resized record with the old layout or a plain record with the newer one.
