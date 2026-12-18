# crates/portuale/src/ebuild_merge/fs_lock.rs
The unmerge filesystem lock and its group form.

## module
- Portage 3.0.84 1071 adds `vardbapi._fs_lock_group()`: the leader holds
  `_fs_lock` for every subprocess spawned inside it so other emerge processes
  wait, while group members' file removal skips the group-excluding lock and
  shared-state writes (preserved-libs registry, env-update, config memory) take
  the second lock. Portuale runs unmerge workers as threads in one process, so
  the cross-process exclusion is the plain `PortageLockfile` on `_conf_mem_file`
  (`<root>/var/lib/portage/config`) and the in-process exclusion is the per-root
  mutex below.

## fn root_unmerge_lock
- Process-wide map root -> `Arc<Mutex<()>>`; serializes the shared-state writes
  that are read-modify-write on one root. Used by `unmerge_pkgfiles_into`
  (files backend preserved-libs/config-memory sections) and around the whole
  deferred retire transaction of `unmerge_one_installed` on database backends.

## fn fs_lock_group
- Takes the plain config-memory lock for a parallel unmerge group
  (`PortageLockfile::acquire_plain`); tests pin that a second holder blocks
  until the group guard drops and that two parallel stale-confmem removals from
  fresh reads keep both removals.

## tests
- `a_group_lock_excludes_a_second_holder_until_released` and
  `parallel_stale_confmem_removal_keeps_both_entries`.
