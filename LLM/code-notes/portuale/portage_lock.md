# crates/portuale/src/portage_lock.rs
Advisory file lock in the shape of Portage's `lockfile` primitive.

## module
- Ports `lockfile(mypath, wantnewlockfile=1)` (lib/portage/locks.py:175). Portage calls this same primitive at several genuinely separate points -- `fetch.py:1315-1330` around a distfile fetch-and-verify sequence, `bintree.py:950`/`:1999`/`:2059` around a `<pkgdir>/Packages` read-modify-write -- so this is a single shared helper rather than one copy per caller.
- The lock itself is `portage_util::lockfile` (see `portage-util/lockfile.md`); closing its fd releases it.
- Portage `unlinkfile=0` (every caller here uses the default): the lockfile itself persists on disk after release, just unlocked, ready for reuse.

## impl PortageLockfile::acquire
- Portage 3.0.84 1071 needs the plain `lockfile(path)` shape beside the
  `wantnewlockfile` one: `acquire_plain` locks the target path itself and leaves
  it behind, while `acquire_new_lockfile` keeps the sibling `.name.portage_lockfile`
  shape and unlinks it on drop; the unmerge group lock uses the plain form on
  `_conf_mem_file` (`<root>/var/lib/portage/config`) and creates the parent
  directory if needed so a fresh root can lock before merging.
- Never truncates: Portage's `os.open(lockfile, O_CREAT)` doesn't `O_TRUNC` either (moot in practice since nothing is ever written to the lockfile, but explicit is cheap and correct).
- Blocks until the lock is available: Portage's default passes no `os.O_NONBLOCK`.

## struct BuildDirLock, struct HeldBuildDir
- Backlog 1530. One process-wide, reference-counted hold per `${PORTAGE_BUILDDIR}`, on Portage's own path (`<category>/.<pf>.portage_lockfile`). It is shared inside the process because the pretend pass, the merge of a binary and the build lifecycle nest on the same directory, and a second lock from the same process would block on itself. Threads of one process are kept apart by `builddir_is_free` and the pretend pass mutex.
- Portage: `_emerge/EbuildBuildDir.py`, `EbuildBuildDir` (also removes the emptied category directory on release). Portage also locks the category directory; here a removed directory is handled by recreating it when the lock file open fails with `NotFound`.
- Lock owners: `ebuild` (`run` in `ebuild.rs`), `merge_one_source_entry`, the scheduler worker (`Built` keeps it until the merge landed), `heal_stale_pins`, `run_staged_pretend`, `merge_binpkg`, `pretend_binary_entry`, `--buildpkgonly`, `--config`.
- The scheduler only waits for a busy directory when nothing is built or building, so two runs never wait on each other while each holds a directory. Portage has no such rule.
- The `._unmerge_/<category>/<pf>` directory is locked by `acquire_unmerge`, in `unmerge_one_installed` (every `-C`, depclean, replacement and remote unmerge) and `ebuild_unmerge::run_unmerge`. `pkg_info` takes the build directory of the version it runs for.
- The scratch trees `_unmerge_src`, `_info_src` and `_config_src` are portuale's own and written per `<pf>`, so the lock of that version covers them. `_info_binpkg` is emptied by every run and has its own lock.
