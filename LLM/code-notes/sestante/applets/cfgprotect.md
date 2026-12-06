# crates/sestante/src/applets/cfgprotect.rs
The config-protect engine shared by `etc-update` and `dispatch-conf` (plan 09.861 slice A). Behaviour read from the original `etc-update` script and Portage's `dispatch-conf`; no code copied.

## fn protect_dirs / mask_dirs
Scan directories: command-line paths, else `$CONFIG_PROTECT`, else `/etc`; all taken below `--root`. Masks: `--protect-mask=DIR` (repeatable; exists so tests need no process environment) plus `$CONFIG_PROTECT_MASK`. make.conf is not read. A protect entry that is a file (not a directory) scans nothing.

## fn scan
Finds `._cfgNNNN_<name>` (exactly four digits, non-empty name) below each directory. Walk: `symlink_metadata`; a symlinked directory and a hidden directory are not entered during the recursion (the original's `-name '.*' -type d -prune`; #873). A hidden directory named as a scan path is still scanned, because the prune applies to the recursion and not to the start point: `etc-update /etc/.git` reports `/etc/.git/config` (test `hidden_dirs_are_not_entered`). This is a known difference from `find`, which prunes its own start point too. A scan directory whose canonical path leaves the canonical root, or that is not a directory, is ignored. An update that is not a regular file, or whose target is a symlink or a non-regular file, is skipped and reported on stderr (never touched). Updates are grouped by target and sorted by number. `masked` is true when the target's directory is below a mask directory.

Known differences from the original find expression (`/usr/sbin/etc-update` `scan()`, find_opts lines 166-172; `bin/dispatch-conf` `dispatch.grind`): the `! -name '.*~'` backup filter and the `-iname`/`features=case-insensitive-fs` matching are not implemented, so `._cfg0000_fstab~` is treated as an update for `fstab~`, and `._CFG0000_fstab` is not recognised. The `! -iname '.*.bak'` filter is likewise absent.

## fn trivially_same
New and old are equal after collapsing white space and dropping blank and `#` comment lines (same idea as the original's `diff -Bbua` filter and Portage's whitespace/comment rule). Non-UTF-8 content is trivial only when byte-identical.

## fn install_keep
Split out of `install` for `dispatch-conf` (review fix): the write half without the `discard`, so a merged (`._mrgNNNN_`) source can be installed through the engine instead of a local copy. Same mode/owner/`write_atomic` behaviour; `install` is `install_keep` plus `discard`, unchanged for `etc-update`.

`install_keep` is the one place that reports `file_changed` (#1007): after the rename succeeded, once per replaced target, so `dispatch-conf` (all three replace paths, merged results included) and `etc-update` cannot drift; a discard-only or `same` run reports nothing. `write_atomic` stays silent because it also writes the archive and log files. A merge's own `/etc/portage` writes belong to portuale, not sestante: portuale owns the merge path and its own event stream, so sestante reports only what its applets write.

## fn write_atomic / install / discard
Step 8 review, every write site of the engine:
1. `write_atomic`: `<dest>.sestante-tmp` created with `create_new` (O_EXCL, so a pre-planted symlink fails), mode 0600, content, `sync_all`, best-effort `chown`, `set_permissions`, one `rename` over `dest`; the temp is removed on any failure. Used for the target (in the target's own directory) and for archive files.
2. `install`: reads the update, keeps the target's mode and owner (the update's when the target is new), refuses a target that became a non-regular file, writes with `write_atomic`, then `discard`s the update. Rename replaces a symlink rather than following it, but a target symlink is already skipped by `scan`.
3. `discard`: `remove_file` of a path whose file name parses as `._cfgNNNN_name`; any other name is an error. Unlink never follows.
Nothing else writes. No ebuild_merge/emerge_build/unmerge code is touched, so no glibc+bash gate. Not covered: a race between the scan and the write (a target swapped for a symlink in between): the rename still replaces the link, not what it points to, so nothing outside the directory is written; the VDB is not locked or read.
