# crates/sestante/src/applets/eshowkw.rs
The keyword table of gentoolkit's `eshowkw`, shared with `equery keywords` (#858). Compared with the host on 14 packages and option sets (`-a`, `-P`, `-S`): byte identical.

## fn render
- Header words read downwards, bottom aligned; a dash in an architecture name turns into a bar (`-P`). Versions are right aligned with `[M]`/`[I]` flags and the revision padded so revisions line up. The slot is written on the first row of a run of equal slots, with a dashed rule between runs.
- Cells: `+` stable, `~` testing, `-` removed, `*` for `-*`, `o` nothing.

## fn shadowed
- The "unused" column is `#` when newer versions (same slot unless `-S`, not masked, with keywords) cover every non-`-` keyword; a stable `arch` of the newer covers `~arch` of the older, not the reverse.
- Deliberate difference: the original joins the per-slot answers slot by slot and so can put a mark on the wrong row when slots interleave; sestante marks the right row.
- Not implemented: `-A`, `-T`, `-B` (layout variants), `-C`/`-O` accepted and ignored (no colour; all repositories are always shown). A package with no version prints `No such package "x"` and exits 1.
- Masks come from `equery::vis::Vis`: package.mask of the repositories, the profile chain and the user, less package.unmask.
