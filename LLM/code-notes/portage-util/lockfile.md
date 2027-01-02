# crates/portage-util/src/lockfile.rs
The one lock primitive portuale shares with Portage.

## module
- Portage locks with `fcntl.lockf` on Linux (`locks.py`, `_get_lock_fn`). A `flock` lock and a `lockf` lock do not exclude each other, so portuale's earlier `flock` locks did not keep Portage out (backlog 1531).
- `F_OFD_SETLK`, measured on 2027-01-02 (kernel 7.3.8): excludes `lockf` in both directions, does not exclude `flock`, and refuses a second descriptor of the same process (`lockf` would grant it). The minimum kernel is 6.1; no compatibility with older portuale locks (owner).
- Open file description locks are inherited by a forked child that does not exec. Rust opens with `O_CLOEXEC`, so an executed child does not keep them.

## fn open_lock_file
- Portage: `os.open(lockfile, O_CREAT | O_RDWR, 0o660)` under umask 0, then `chown` to `portage_gid` for a file that did not exist (`locks.py`, `_lockfile_iteration`). Here `fchmod` after creating, because changing the umask is process-wide.

## impl Drop for FileLock
- Portage `unlockfile` with `unlinkfile`: unlink only while the file has one link.
