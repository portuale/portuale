# crates/portuale/src/remote/removal.rs
Remote `--unmerge` and `--depclean` (#1167).

## module
- Owner, 2026-12-23: ponte (the web front end) must manage a machine as portuale does; `--unmerge` first (ponte P64), `--depclean` added the same day. `--prune`, `--rage-clean` and sets stay out.
- No removal logic of its own: selection is `run_unmerge_pretend` / `run_depclean_pretend` on the client stand-in (`place_client_root`), execution is `run_unmerge_stage` (`__helper remote-unmerge`, which calls the shared `unmerge_one_installed`) plus `run_unmerge_post_stage` (`__helper remote-unmerge-post`: info-dir regeneration and the preserved-libs notice). The hand-off is in `run_unmerge_pretend` (`take_remote_exec`), so a published remote exec never reaches `execute_unmerge`.
- `remove_on_client` passes the resolved client config values the helper needs (`FEATURES`, `PKGDIR`, binpkg/compression , `UNINSTALL_IGNORE` and the log variables); `FEATURES=unmerge-backup` makes the helper build the backup binpkg before removal.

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
- Unmerge hooks' elog is flushed by the helper; the info-dir regeneration and preserved-libs notice run once after the last package.
- `--depclean --exclude` and `--with-bdeps` are not admitted: the local depclean does not read them.
- `--dynamic-deps` reads the server's repositories, as a remote resolve does.

## fn unmerge_env_exports
An empty value is exported: `UNINSTALL_IGNORE=""` ignores nothing and `PORTAGE_LOGDIR=""` switches the log directory off, as in a local removal. The `custom` and `mail` elog modules run on the client and need their `PORTAGE_ELOG_*` values.
