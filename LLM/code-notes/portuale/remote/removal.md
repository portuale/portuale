# crates/portuale/src/remote/removal.rs
Remote `--unmerge` and `--depclean` (#1167).

## module
- Owner, 2026-12-23: ponte (the web front end) must manage a machine as portuale does; `--unmerge` first (ponte P64), `--depclean` added the same day. `--prune`, `--rage-clean` and sets stay out.
- No removal logic of its own: selection is `run_unmerge_pretend` / `run_depclean_pretend` on the client stand-in (`place_client_root`), execution is the `[uninstall]` row stage (`run_unmerge_stage`). The hand-off is in `run_unmerge_pretend` (`take_remote_exec`), so a published remote exec never reaches `execute_unmerge`.

## fn run_remote_removal
- The argv handed to `pretend::run` is built here, not by `to_emerge_argv`: `--root`, `--config-root` and friends must not move the selection off the client stand-in.
- `--deselect` is refused.
- The client vdb must be `<root>/var/db/pkg`: the world clean-up on the client reads it there.

## fn depclean_refusal
- `place_config_root` leaves a `make.profile` it cannot remap alone, and the profile chain then resolves to nothing without an error (see `config_place.md`). An empty system set is therefore refused. Local depclean has no such check.
- `--depclean-lib-check` (`lib_consumer_scan`) stats the files to key objects and follow soname links; the stand-in has no files, so running it there would be an approximation. The `NEEDED.ELF.2` sonames alone prove the scan empty (no scanned package provides a soname a kept package needs); otherwise the run is refused. Running the scan on the client would need the client binary installed, which `--pretend` must not do.

## fn run_deselect_helper
- A remote merge records in the client's world (see `world.md`); a removal drops the atom with the same `deselect_from_world` the local unmerge uses, run on the client.

## Residues
- `unmerge-backup`, elog modules, the info-dir regen and the preserved-libs notice of a local unmerge are not run on the server side of a remote removal; the client's `ebuild unmerge` does what it does for an `[uninstall]` row.
- `--depclean --exclude` and `--with-bdeps` are not admitted: the local depclean does not read them.
- `--dynamic-deps` reads the server's repositories, as a remote resolve does.
