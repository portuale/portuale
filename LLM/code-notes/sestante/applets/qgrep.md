# crates/sestante/src/applets/qgrep.rs
`qgrep -J` (#857, S2): grep the `<pf>.ebuild` stored in each installed entry.

## fn search (#857)
- The pattern is a substring by default, a regular expression with `-e` or `-x` (the regex crate; the original's BRE/ERE differences are not reproduced). Later words are package names, matched exactly. `-I` inverts, `-i` folds case, `-s` skips lines whose first non-blank character is `#`, `-S` skips lines matching a second pattern, `-c -l -L` as in the original, `-A/-B` up to 254 lines with `-` for context and `--` between groups, `-q` drops the label, `-vv` adds the line number, `-N` and `-R` label with the atom.
- Skipped lines are never reported but still serve as context.
- Decision: exit 0 when anything was reported, else 1. The original returns 1 whenever an atom filter skipped any package (a bug, source read), which we do not copy.
- Output equals the host's `qgrep -J` for `-e`, `-vv`, `-N -c`, `-A1 -B1`, `-s -i` (2026-11-29).
- Without `-J` the original searches the tree, and `-E` eclasses; both need the repository layer (#858): "not implemented yet", exit 2.
