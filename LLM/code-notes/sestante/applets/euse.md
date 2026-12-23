# crates/sestante/src/applets/euse.rs
`euse`: describe USE flags (`-i`/`-I`/`-a`) and edit them (`-E`/`-D`/`-R`/`-P`, `-p package`) in `make.conf` or `package.use`.

## fn run
Read-only forms: `-i`, `-I`, `-a`, with `-g`/`-l`. The editing forms `-E -D -R -P -p` write
`make.conf`/`package.use` (see "writing edit forms" below). Exit 1 when nothing matched (the
original exits 0). Deliberate differences from gentoolkit's euse:
- global descriptions also come from `profiles/desc/*.desc` (as `<file>_<flag>`);
- `-I` does not prefix the description with the use.desc path (a grep side effect of the original);
- `-a` lists flags that are on, from every layer, USE_EXPAND flags included, and shows no
  package.use mentions;
- local descriptions are wrapped at 70 columns without trailing blanks;
- `-I -l` lists local flags of installed packages only, as the original.
Local version rows: `[A P B]` = result, package.use, ebuild IUSE default; a version whose IUSE does
not have the flag prints no brackets.
Column `G` is make.globals' `USE` (see the note of `Settings::load` in `useflags.rs`).

## writing edit forms (2026-12-01, backlog #874)

Owner 2026-11-30 lifted the "never writes" rule for euse (a tool whose
purpose is writing may write). The original is `/usr/bin/euse`
(gentoolkit 0.8.2, a bash script, not `python3 -c "import gentoolkit.euse"`:
there is no such module on the host).

Gap table, original form x port behaviour (`euse -E/-D/-R/-P [-p pkg]`):

- `-E/--enable flags` (global): add `flag` to the merged `USE`. Port does
  the same; unknown flag or masked flag is exit 2 (the original's
  `add_flag` errors the same way). Already-enabled is a stderr warning,
  no write, exit 0.
- `-D/--disable flags` (global): record `-flag`. Same-as-enable
  validation, including the original's quirk of refusing a *masked* flag
  even when disabling.
- `-R/--remove`, `-P/--prune` (global): drop both signs from `USE`. `-R`
  and `-P` are the same action in the original too (`ACTION="prune"`).
- `-p/--package pkg` with `-E/-D/-R`: edit `package.use` instead of
  `make.conf`. `-E` upserts `pkg flag` (warns but still writes when
  already enabled, like the original); `-D` upserts `pkg -flag`; `-R`
  scrubs the flag and drops the line when the atom is left alone. `-p`
  alone adds. Package validation (exists in the tree, valid atom shape,
  known flag, IUSE membership warn) mirrors `modify_package`.
- No-prompt rule: bare `-E`/`-D` with no flags is exit 2 here; the
  original sleeps 5 s and then changes *every* known flag.
- No `make.conf.euse_backup`: the original copies one; the port writes
  atomically (tmp + rename) instead.
- New in the port: `--pretend` (dry run, prints the plan, writes
  nothing) and `--json` (one object per edited flag:
  `action/flag/file/package/pretend`).
- Matching differences: global `-p` add matches the atom literally as
  the first token (the original greps a substring); prune matches
  versioned/operator atoms per package, but a `-` suffix only counts with
  a version digit after it (see `atom_covers_pkg` below), while the
  original's `pkg_re` greps `pkg(-ver)?` as a substring.
  `known` also accepts metadata.xml local flags (a superset of the
  original's use.desc + use.local.desc check). Package ACTIVE starts from
  package.use/global only, not ebuild IUSE defaults (same effective
  state; may record a redundant explicit entry). Wrap past 70 columns
  uses ` \` + 5-space indent (cosmetic; the original's `sed` trimming is
  not reproduced exactly).

Write sites (review #874: every path below resolves inside `--root` first and
creates missing parents only below the checked ancestor, then writes with
tmp `*.euse-tmp` + rename; a dangling or escaping link is refused before
anything is created, and an existing path resolves to the real file, so an
in-root link stays a link):

1. `edit_global`, file shape: `atomic_write` of `<root>/etc/portage/make.conf`
   with `replace_use_blocks` (every `USE` block replaced by the merged
   value, as the original rewrites each block; appended when none).
2. `edit_global`, directory shape: `atomic_write` of the last file under
   `make.conf/` holding `USE`, or a new `make.conf/euse` when none does.
3. `prune_dir`: `atomic_write` of *each* `make.conf/` file that mentions
   a pruned flag (a single-file rewrite cannot unset what an earlier
   file still sets); each file reports only the flags it really sets
   (review #874 M3).
4. `edit_package_file`, both shapes: `atomic_write` of `package.use`
   (file) or `package.use/<pn>` (directory, created when missing).
   `clean_package_use` then removes every file left with only blank lines
   (not just the ones this edit emptied), skipping links that escape the
   root (review #874 M1). `atom_covers_pkg` matches `pkg` or `pkg-` only
   when a version digit follows the dash (same rule as `split_package`), so
   `app-misc/foo-bar` never matches `app-misc/foo` (review #874 I3); the
   original's `scrub_use_flag` greps `pkg(-ver)?` as a substring and does
   match it. Same digit rule in `Settings::package_flag` (`useflags.rs`).

Every completed `atomic_write` reports `file_changed` for the path it renamed
onto (`events.md`); the `--pretend` branches return before the write and report
nothing, and `clean_package_use`'s removals are not writes and report nothing.

Residue #903 (fixed 2026-12-03): `edit_global` used to warn on stderr
that a `make.conf/` *directory* was invisible to the profile reader. The
reader now accepts the directory shape: `portage-profile`
`resolve/scalar_layers.rs` builds its file list from
`portage_util::recursive_config_files` (Portage's `_recursive_file_list`,
`config.py:404-417` `getconfig(..., recursive=True)`), so the edit is
visible to `-i`/`-a` and to `emerge --info`, and the warning is gone.
`make_conf_files` here calls the same shared walk (a unit test pins the
agreement), so the edit forms and the reader read the same files in the
same order: hidden files, `~` backups and `VCS_DIRS` are skipped, nested
directories are walked. The `package.use` directory shape is read and
written consistently.

Minor review items M2/M4/M6-M11 (kept, recorded 2026-12-01; the original
is gentoolkit 0.8.2, `/usr/bin/euse` on this host):

- package prune in dir shape edits only the `pn` file; the original scans
  every file (`modify_package` remove branch, `grep -rle "${pkg_re}"`).
- `clean_package_use` removes whitespace-only files silently; the original
  removes only 0-byte files (`find -size 0`) and echoes each one.
- global `-p` add matches the atom literally as the first token; the
  original greps a substring (`modify_package`, `grep -E "^[^#]*${PACKAGE} "`).
- `+flag` tokens in `USE` are left alone by prune (both signs are dropped,
  `+flag` stays); the original's `remove_flag` strips only the exact
  ` flag ` word too, so the quirk matches.
- a masked flag is refused even for `-D` (the original's `add_flag` errors
  on masked flags whichever sign is added).
- the global edit merges only the `make.conf` files' own `USE`; the
  original starts from the portageq-merged `USE`, so profile and environment
  contributions get written back into `make.conf` (the port never
  duplicates them there).

## fn signed_flag (#1142)
A `-flag` word reaches the applet only after `--` (before it, `args::parse` reads options). `-E` then records
`-flag` as `-D` does; `-D` is unchanged; `-R`/`-P` prune the flag. The original has no such form: its shell
option loop takes every `-` word as an option. `--json` reports the action done (`disable` for `-E -- -flag`).
