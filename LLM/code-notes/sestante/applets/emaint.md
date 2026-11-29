# crates/sestante/src/applets/emaint.rs
`emaint`, the first applet whose purpose is to write (plan 09.860, slice 1: `world`, `cleanresume`, `cleanconfmem`). Behaviour comes from the file formats, not from Portage's output; the original modules (`portage/emaint/modules/`) were read for behaviour only.

## fn run
- `--check` (default, `-c`) reports; `-f/--fix` writes. `--check` with `--fix` is a usage error. Several commands may be named; they run in order. Exit: 1 when check finds a fixable problem, 0 when clean or fixed, 2 for usage, unreadable state, bad JSON, or a command not done yet (`logs merges binhost movebin moveinst sync all`; `sync` is a non-goal).
- A missing state file is nothing to do (exit 0, no output). Output: `<command>: <stale|removed|note>: <item>: <why>`; `--json` one object per finding. Clean runs print nothing.

## fn world
- A line is stale when it parses as an atom and names no installed package (read through `ReadDb`, so every `--vdb` backend works) and no ebuild of the repositories `repos.conf` names. If the tree cannot be opened only the installed packages count. Slot, USE and repo parts of the atom are ignored; an unversioned atom is a category/name lookup, a versioned or wildcard one goes through `match_from_list` over `cat/pf` strings.
- Never removed: comments, blank lines, `@sets`, lines that are not atoms. A set is reported as a `note` (no effect on the exit code, never removed) only when it is not built in, has no `etc/portage/sets/NAME` file and no `[NAME]` section in `etc/portage/sets.conf`. Sets defined inside a repository's `sets/` are not looked at, so such a set may get a note it should not.
- Risk accepted: with an empty or unsynced tree, `--fix` drops every world entry that is not installed. Check first.

## fn cleanresume
Stale: a `resume` or `resume_backup` key whose value has no non-empty `mergelist` array. Fix deletes those keys; every other key keeps its order and value. The file is re-written as compact JSON (no spaces, as Portage writes it). The reader/writer is `emaint/jsonval.rs` (sestante has no JSON dependency); numbers are kept as written.

## fn cleanconfmem
`var/lib/portage/config` is a JSON object path -> hash. An entry is stale when `<root>/<path>` does not exist (`symlink_metadata`, so a dangling symlink counts as present). Only the plain file is handled; the config memory a SQLite or redb VDB may hold is not touched.

## Step 8 review: every write site
The only write is `replace_file`, called at three sites, one per command (`world`, `cleanresume`, `cleanconfmem`), each only when `fix` is set and something is stale. It writes `<file>.emaint-tmp` next to the target, copies the target's permissions, then renames over it; on failure the temp file is removed. The state is complete in the temp file before the rename, so a reader sees the old or the new file. Targets are fixed paths under `--root`. Nothing opens the VDB for writing (`ReadDb` has no write methods), takes no VDB lock (the files above are not VDB entries), and nothing is in the merge path, so no glibc+bash gate. Not covered: a concurrent emerge writing the same file between our read and rename loses our edit or ours loses theirs; Portage's emaint has the same window.
