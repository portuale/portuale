# crates/portuale/src/env_d.rs
The single `/etc/env.d` parser and collator, shared by portuale's merge-time `env_update` and sestante's `env-update` (`portuale::env_d`).

## module
- Backlog #1325 (2026-12-24): `COLON_SEPARATED` and `SPACE_SEPARATED` declared inside env.d files were ignored, so a variable such as `XDG_DATA_DIRS` kept only the last file's value. Portage 3.0.84 (`lib/portage/util/env_update.py`, `_env_update`) reads every file first, unions the default and declared key sets, then collates all files in sorted order. A declaration in a later file therefore also applies to earlier files.
- Backlog #1326 (2026-12-24): env.d continuations, `export`, quotes and comments were dropped or garbled by a per-line regex. Portage reads env.d with `getconfig` (`lib/portage/util/__init__.py`): shell-style words (single/double quotes, backslash escapes, adjacent quoted parts concatenated), optional leading `export`, comments, and multi-line quoted values. `getconfig(..., expand=False)` does not expand variables.
- Backlog #1387 (2026-12-25): invalid lines were skipped silently. Portage reports a `ParseError` (`Invalid token '...' (not '=')`, `No closing quotation`, `Invalid variable name '...'`) from `getconfig`, which `_env_update` prints with `writemsg(..., noiselevel=-1)`. Portuale formats the same causes with the file path and 1-based starting line as `!!! "<path>", line N: <message>` on stderr.
- Deliberate differences from Portage's `getconfig`, for a healthy merge: only the invalid logical line is dropped (valid lines in the same file and other files still contribute), and an unterminated quote is reported instead of crashing the merge. One assignment per logical line is accepted; multiple assignments on one line are an invalid line (`Invalid token`).

## fn parse_env_d
- Reads through `portage_profile::literal_assignments`, the `make.conf` reader without variable expansion, as Portage uses one `getconfig` for both. A second word parser lived here until the 2026-12-27 review. What it kept: CRLF, a quoted multi-line value keeps its newlines, `\`+newline inside quotes disappears, `X=1#no` is `1`, `V="a""b"` is `ab`, `W=a"b c"` is `ab c`, `content of x/f` reports `Invalid token 'of' (not '=')`.
- What changed with it, all in unusual lines: `\$` and `` \` `` inside double quotes keep their backslash (`getconfig` with `expand=False` does too), an unquoted word continued with `\`+newline gets a space instead of being joined, and `;` is part of a bare word instead of an error.
- One assignment per logical line. Returned map is last duplicate wins (Portage's dict update); errors are paired with their starting line.

## fn collate_env_d
- Default key sets are the two `SPACE_SEPARATED` keys (`CONFIG_PROTECT`, `CONFIG_PROTECT_MASK`) and the twelve `COLON_SEPARATED` keys (`ADA_INCLUDE_PATH` ... `ROOTPATH`), plus every token declared by any file's `SPACE_SEPARATED`/`COLON_SEPARATED` (split on whitespace). The two control keys are never exported.
- For each cumulative key, files are visited in sorted filename order; space-separated values split on whitespace, colon-separated on `:`; empty tokens are dropped and duplicates keep the first occurrence. If a key is in both sets, the space list wins, matching Portage's space loop deleting the key before the colon loop.
- Remaining keys are scalars; later files (and later assignments within one file) win. `env` contains only non-empty cumulative lists plus all scalars, with `LDPATH` kept in `colon_separated` (callers write `ld.so.conf` and leave it out of `profile.env`).
- `parse_env_d` is also used by `env_update::info_dir_values` (INFOPATH/INFODIR values for `info_dirs_inodes`/`info_files`).

## fn is_env_d_filename
- Moves portuale's existing filter here so both callers share it: at least 3 chars, two leading ASCII digits, not a dotfile, not ending `~` or `.bak` (Portage `env_update.py`, env_update file listing).
