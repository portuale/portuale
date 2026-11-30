# crates/sestante/src/applets/etc_update.rs
`etc-update`, non-interactive only (plan 09.861 slice A). Engine in `cfgprotect.rs` (see its note).

## fn run
Default lists pending updates and writes nothing. Modes from the original's `--automode`: `-3` and `-5` replace each target with its newest update (the original's `-5` only drops `mv -i`; with no prompting they are the same here), `-7` removes every update. `-9` asks for a typed YES in the original, so it is refused (exit 2) like any value that would need a prompt. `-p/--preen` merges only updates that differ in comments and white space (the original's trivial-change rule), stops at the first non-trivial update of a target, and leaves the rest. A target that does not exist is never trivial. A masked target is merged by `-p` (the original moves masked updates to the live file unasked). `-q` hides the lines of write modes; `-V` prints the sestante version, not Portage's; `-d` and `-v` of the original are not options here (`-v` is accepted and ignored). Exit: 0 shown or handled, 1 nothing pending, 2 usage or I/O error or a mode that would prompt.
Output: `<pending|masked|merged|discarded>: /etc/x: ._cfg0000_x ...`; `--json` one object per target.
Several updates of one target: `-3/-5` installs the highest number and removes the older ones.

## Step 8 review: every write site
All writes go through `cfgprotect::install` (replace target via temp + rename, then unlink the update) and `cfgprotect::discard` (unlink of a `._cfgNNNN_` name). Called from: Merge (newest update installed, older ones discarded), Discard (every update), Preen (trivial update: install, or discard when identical). List mode calls neither; the test compares a before/after snapshot of the tree. Targets and updates come from `scan`, which stays below `--root` and skips symlinks (test `symlinks_are_not_followed`); only names matching the update pattern can be unlinked (test `only_cfg_names_are_touched`). Not in the merge path, no glibc+bash gate.
