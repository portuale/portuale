# crates/sestante/src/applets/dispatch_conf.rs
`dispatch-conf`, non-interactive only (plan 09.861 slice A). Engine in `cfgprotect.rs`.

## fn run
The original has no options and is interactive. Here: default or `--list` lists and writes nothing; `--auto` applies the rules below and lists what is left; `--list` with `--auto` is a usage error. Exit as `etc-update` (0 / 1 nothing / 2).

## fn settings
Reads `etc/dispatch-conf.conf` below `--root` (simple `key=value`, quotes stripped): `archive-dir` (default `etc/config-archive`, joined below the root, `${EPREFIX}` dropped), `replace-unmodified` (default no, as the original), `auto-merge` (default yes; `replace-wscomments` of the original is read as the same switch). `use-rcs` and the rest are ignored: the archive is always plain files. Deliberate difference: the original defaults the whitespace/comment rule to no; here `--auto` is an explicit request, so the default is yes.

## fn process
Per target, updates in number order: update identical to the target: the update is removed; trivial change (comments/white space, `auto-merge`), a masked target, or the target equal to the archived `.dist` with `replace-unmodified`: replaced. Anything else stops that target and stays pending. Before a replacement the current file is copied to `<archive>/<path>`, and the update to `<archive>/<path>.dist` afterwards (the original's `.dist` meaning: the last version that came with the package). Only the latest copy is kept; the original's `.1`..`.9` rotation and the `.dist.new` step are not done, nor `frozen-files`, `diff3` merging, or the interactive menu.

## Step 8 review: every write site
(1) `cfgprotect::install` and `cfgprotect::discard`, as in the `cfgprotect` note, only under `--auto`. (2) `archive_write`: creates the archive directory (default mode, not 0700 as the original); first checks that the nearest existing ancestor of the archive directory is canonically below the canonical root and refuses otherwise (test `dispatch_archive_cannot_leave_the_root`; nothing is created before the refusal), then `create_dir_all` and `write_atomic`. Check/list mode writes nothing (snapshot test). Archive files replace an existing file or symlink by rename, never follow it. Not in the merge path, no glibc+bash gate.
