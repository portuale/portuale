# crates/portage-vdb/src/sqlite/write.rs
`SqliteDb`'s write side: `SqliteTxn` and the derived tables.

## module
- The write side landed as plan step S2.5; see the crate module doc, "Write transactions", for the model.

## fn SqliteTxn::seal_entry
- Value shaping is lossy, like Portage's consolidation (`errors="replace"`, #309).

## fn SqliteTxn::copy_entry_file
- Stores the bytes with `FILE_MODE` (`0100644`), ignoring the source mode, like Portage's `shutil.copyfile` under its 022 umask (#1395). The old code read the source metadata's mode (as with `std::fs::copy`) and stored that instead.

## fn derive_needed
- Ports Portage's `NeededEntry.parse`.
