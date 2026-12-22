# crates/sestante/src/applets/cfgprotect.rs
The config-protect engine shared by `etc-update` and `dispatch-conf` (plan 09.861 slice A). Behaviour read from the original `etc-update` script and Portage's `dispatch-conf`; no code copied.

## fn protect_dirs / mask_dirs
Scan directories: command-line paths, else `$CONFIG_PROTECT`, else `/etc`; all taken below `--root`. Masks: `--protect-mask=DIR` (repeatable; exists so tests need no process environment) plus `$CONFIG_PROTECT_MASK`. make.conf is not read. A protect entry that is a file (not a directory) scans nothing.

## fn scan
Finds `._cfgNNNN_<name>` (exactly four digits, non-empty name) below each directory. Walk: `symlink_metadata`; a hidden directory is not entered during the recursion (the original's `-name '.*' -type d -prune`; #873). Directory links are followed, see the next section. A hidden directory named as a scan path is still scanned, because the prune applies to the recursion and not to the start point: `etc-update /etc/.git` reports `/etc/.git/config` (test `hidden_dirs_are_not_entered`). This is a known difference from `find`, which prunes its own start point too. A scan directory that does not resolve to a directory inside the root is ignored. An update that is not a regular file, or whose target is a symlink or a non-regular file, is skipped and reported on stderr (never touched). Updates are grouped by target and sorted by number. `masked` is true when the target's directory is below a mask directory.

Known differences from the original find expression (`/usr/sbin/etc-update` `scan()`, find_opts lines 166-172; `bin/dispatch-conf` `dispatch.grind`): the `! -name '.*~'` backup filter and the `-iname`/`features=case-insensitive-fs` matching are not implemented, so `._cfg0000_fstab~` is treated as an update for `fstab~`, and `._CFG0000_fstab` is not recognised. The `! -iname '.*.bak'` filter is likewise absent.

## fn scan / fn resolve_dir / struct Walk: directory links (#1124, owner 2026-12-22)
Decision: follow links to directories inside the protected directories (`/etc/portage -> /.gentoo/etc/portage`), with loop protection. The root stays `--root`/`$ROOT`/`/`: no `EPREFIX`, and the agent allowlist is unchanged.

Upstream does not do this. Portage's `find_updated_config_files` (`lib/portage/util/__init__.py`) and `dispatch-conf` `grind` run `find <path>` without `-L`, so a link met in the walk is never entered, and a start point that is itself a link is not entered either; `etc-update` runs `find "${path}"/`, which follows the start point only. This is a deliberate difference.

- `resolve_dir` reads links as a chroot would (absolute text from the root, `..` stops at the root), so nothing outside `--root` is reached. The older `canonicalize` + `starts_with(root)` check ignored an absolute link under another root. 40 links at most, as the kernel does.
- A link to the directory holding it or to a parent of that directory (`.`, `..`, `/`) is not followed: it would scan above the protected tree. Other cycles end through `seen`, the set of link-free directories already scanned.
- A link whose own name starts with `.` is not followed (same as the prune). The names on the way to its target do not count (`/.gentoo`).
- A link named `._cfgNNNN_*` is an update, not a directory link.
- Plain directories are scanned before queued links, so a file reachable both ways is listed once, under its own path.
- `Pending::target` is the link-free path: every read and write uses it, so no write goes through a link that the kernel would resolve outside `--root`. `Pending::name` is the path found under; it is what is shown. `dispatch-conf` `frozen-files` matches either. The archive is keyed by `target`.
- `CONFIG_PROTECT_MASK` is matched as text against the path of the directory as found (`name`), so a mask on `/etc/portage` still applies through the link.
- Not covered: a followed directory that an unprivileged user can write lets that user plant updates there, or swap a component between scan and write. The same is true of any such directory inside the protected tree; following links can reach more of them.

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

## enum Node, fn read_node, fn link_leaves_root, fn write_link_atomic, fn install_keep: links in the protected tree (#1017, 2026-12-06)
Decisions of the owner, all decided 2026-12-06:
- D1 link over link with different text: listed, shown as `SYM:` lines, `u` replaces the link atomically, `m` is refused ("both files are symlinks, so they will not be merged"), `etc-update -3/-5` replace like a file, `-7` removes the update.
- D2 link over a regular file and the reverse: shown with a `type: file -> symlink` (or `symlink -> file`) line; `u` replaces one with the other; the target is never followed to compare. This drops Portage's `diff_mixed` read-through.
- D3 regular update over a target link: the link itself is replaced, its destination is never written, in both tools.
- D4 update link with no current target: installed as a link, nothing archived for the missing old side.
- D5 a relative update link that climbs above `--root` is skipped with `link leaves the root`; an absolute text is read in the root's namespace and accepted. Nothing is ever followed, so this is a policy for what a scratch root may be told to contain, not a security boundary.
- D6 equal link text drops the update; a link change is never trivial and never a CVS change; it is applied by `--auto`, `-3`, `-5` and `-p` only on a masked target, or (dispatch-conf) when `replace-unmodified` finds the archived `.dist` link equal to the current one.

`Node` is `File(bytes)`, `Link(text)` or `Missing`; `read_node` uses `symlink_metadata` first and `read_link` for a link, and `fs::read` only after the metadata said "regular file". Directory, fifo and device give an error, so `walk` keeps skipping those. `Node::same` is exact (a file `x` and a link to `x` differ); `Node::trivially_same` applies the comment/white-space rule to two files and exact text to two links.

The two tools disagree in Portage 3.0.83 about a regular update over a target link, and sestante follows neither. `etc-update` (`do_mv_ln`, bug 330221) resolves the link text and replaces the link's destination: with absolute link texts that writes outside the tree. Probe (`LLM/evidence/09.1017/s0.md`): the destination file `c.crt` ended up holding the update's text while the link stayed. `dispatch-conf` diffs the update against itself in `diff_mixed` for a link to a regular file, concludes "same file", deletes the update and keeps the link and the old content: the update is lost silently. Sestante replaces the link by the file in both tools (D3).

Step 8 review of the write sites this adds or changes:
1. `write_link_atomic`: `<dest>.sestante-tmp` created with `symlink` (a leftover is unlinked first; `symlink` fails on an existing name, so nothing is followed), best-effort `lchown` to the old target's owner (the update's when the target is new), one `rename` over `dest`. A rename replaces a link or a file and never follows; a directory at `dest` makes it fail.
2. `install_keep`: refuses a directory, fifo or device target; for a file update over a link target the mode and owner come from the update, since the link has none that matters; reports `file_changed` for the link path after the rename.
3. `archive_write` in `dispatch_conf.rs` (archive and `.dist`): a link is archived as a link through `write_link_atomic`, after the same `ensure_below_root` check.
4. `discard` unlinks and never follows (unchanged).

Reads that are not `read_node`, after the grep gate: `scan` canonicalizes the root and the scan directories only; `read_node` reads a file after `symlink_metadata` proved it regular; the dispatch-conf config file, the root and the archive/log directories (`settings`, `archive_path`, `ensure_below_root`, `open_log`) keep their canonical root checks. `run_merge` reads the metadata of the update with `symlink_metadata`, and only a regular update reaches it because `m` is refused for links.
