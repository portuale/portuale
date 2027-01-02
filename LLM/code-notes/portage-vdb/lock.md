# crates/portage-vdb/src/lock.rs
The VDB lock and the world file locks, shared with Portage.

## struct VdbLock
- Portage `vardbapi.lock()` (`vartree.py`) is a reentrant `lockdir(<vdb>)`; `_MergeProcess._lock_vdb` holds it for a whole merge unless `FEATURES=parallel-install`. Portuale always holds it for the whole merge or unmerge (owner, 2027-01-02); builds stay parallel.
- Held by: `merge_after_install` (from after `instprep`), `merge_binpkg` (from the collision check), `unmerge_one_installed`, `ebuild_unmerge::run_unmerge`, `execute_unmerge` (the whole removal), global updates, `next_counter`, `emaint merges --fix`, and `portuale vdb` for a `files:` target. `portuale vdb mount --rw` does not: its writer is Portage, which already holds it.
- Order: build directory, VDB, unmerge directory, then world and config memory.
- The preserved libs registry has no lock of its own. Portage takes one only while it already holds the VDB lock (`vartree.py` 2339, 5078, 5121, 5232), so it would exclude nobody here.
- One process shares one hold, so threads are not excluded by it: `next_counter` takes a mutex of its own.

## const VDB_LOCK_VAR
- Portage passes `PORTAGE_INHERITED_LOCKS` to its subprocesses for the same reason. Here a phase of `preinst`, `postinst`, `prerm` or `postrm` gets the variable, and a portuale it runs does not lock again.
- The holder must be an ancestor, so that a daemon started by a `pkg_postinst` does not skip the lock later. A phase under `pid-sandbox` cannot see the holder, so a value from another pid namespace is trusted.
- `phase-functions.sh` keeps `PORTUALE_*` out of `environment.bz2`.
- A Portage tool run from such a hook does not read this variable and waits for ever; only the waiting message shows it.

## struct WorldLock
- Portage `WorldSelectedSet.lock`: `lockfile(file, wantnewlockfile=1)` on `world`, then on `world_sets` (`_sets/files.py`).
