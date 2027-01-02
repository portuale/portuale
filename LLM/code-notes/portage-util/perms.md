# crates/portage-util/src/perms.rs
Owners, groups and modes of what portuale writes (backlog 1536). The owner approved "adopt the portage user, permissions compatible".

## module
- Portage `apply_secpass_permissions` below root sets no uid, and sets the gid only when the `chown` succeeds. Every helper here is best effort and never fails its caller for an owner or mode; only a directory that cannot be created is an error.
- `apply_permissions` with `mask >= 0` ORs the mode bits into the old ones and strips the mask; without a mask the mode is exact (`util/__init__.py`).
- A symbolic link is never followed by a permission change. `replace_keeping` does follow it to find the file to replace, as `atomic_ofstream` does.
- The user and group are `portage` by name (`PORTAGE_USERNAME`, `PORTAGE_GRPNAME`), from `portage_ids`.

Citations are relative to the installed `portage` package (3.0.84).

| Path | When | Owner:group | Mode | Portage | Portuale |
|---|---|---|---|---|---|
| `var/lib/portage` | a run takes the VDB or world lock, or writes there | group portage | `|= 02750`, `o-w` | `package/ebuild/config.py`, `_init_dirs` (`dir_mode_map`) | `ensure_state_dirs`, `create_state_dir` |
| `var/cache/edb` | same | group portage | `|= 0755`, `o-w` | same | same |
| `var/lib/portage/preserved_libs_registry` | newly created | group portage | `0660` | `util/_dyn_libs/PreservedLibsRegistry.py`, `store` | `portage-vdb` `set_preserved_libs` |
| `DISTDIR` | created by portuale | group portage | `|= 0775`, `o-w` | `package/ebuild/fetch.py`, `_ensure_distdir` | `create_distdir` |
| distfiles, `.__download__`, `._checksum_failure_*`, `.layout.conf.*` | after each attempt, failed too, and when already verified | group portage | `|= 0664`, `o-w`; symlinks skipped | `package/ebuild/fetch.py`, `fetch` | `portuale` `fetch::share_distfile`, `mrg-director` |
| `PKGDIR` category and package directories | created | gid of `PKGDIR` | `|=` `PKGDIR & 02070` | `dbapi/bintree.py`, `_ensure_dir` | `create_dirs_inheriting` |
| binary packages, `Packages`, `Packages.gz` | written | gid of `PKGDIR` | `|=` `PKGDIR & 060` | `dbapi/bintree.py`, `_file_permissions`, `_pkgindex_write` | `inherit` |
| elog files, `summary.log` | written | uid (root only) and gid of the parent | `|=` parent `& 060` | `elog/mod_save.py`, `elog/mod_save_summary.py`, `process` | `inherit_with_owner` |
| build logs | opened | portage (uid as root):portage | `0660` | `util/_async/PipeLogger.py`, `_start` | `set_portage_owned` |
| `emerge.log` | created | portage (uid as root):portage | `0660` | `_emerge/emergelog.py`, `emergelog` | `set_portage_owned` |
| depcache top directory | an entry is written | group portage | `|= 02070`, `o-w` | `dbapi/porttree.py`, `_init_cache_dirs` | `create_depcache_dir` |
| depcache subdirectories | created | group portage | `|= 0775` | `cache/fs_template.py`, `_ensure_dirs` | `create_depcache_dir` |
| depcache entries | written | group portage | `0664` | `cache/flat_hash.py`, `_setitem`; `fs_template.py`, `_ensure_access` | `ebuild_phases::depend_phase` |
| `counter`, `.mirror-cache.json`, binhost `Packages` cache, Manifest | replaced | kept from the old file | kept | `util/__init__.py`, `atomic_ofstream` | `replace_keeping` |

- `--regen` writes into the repository through the same `regen::write_entry` and gets none of the depcache permissions.
- Existing log subdirectories are left as they are (`log_dirs`).
- Not covered: `sestante`'s own webrsync directory and binhost rewrites.

## fn create_dirs_inheriting
- Portage also applies the `PKGDIR` bits to components that already exist; here only directories created now get them.

## fn replace_keeping
- A new file gets `new_mode`; Manifest and binhost cache writes keep their previous `0644`. Portage instead gives a new file what the umask leaves.
