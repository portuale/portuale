# crates/sestante/src/applets/eshowkw.rs
The keyword table of gentoolkit's `eshowkw`, shared with `equery keywords` (#858). Compared with the host on 14 packages and option sets (`-a`, `-P`, `-S`): byte identical.

## fn render
- Header words read downwards, bottom aligned, or from the first line with `-A top`; versions are right aligned by default and left aligned with `-A top`. A dash in an architecture name turns into a bar (`-P`). Versions carry `[M]`/`[I]` flags and the revision is padded so revisions line up. The slot is written on the first row of a run of equal slots, with a dashed rule between runs.
- `-T versionlist` transposes the table: one value column per version, the versions rotated where the header was (dropping wholly blank positions), the `repo` values still upright, and a rule after the header, the arches and the slot row. Capture: `LLM/evidence/02.959/t10-capture.txt` (rule 2).
- Cells: `+` stable, `~` testing, `-` removed, `*` for `-*`, `o` nothing.
- `-B` bolds the even arch columns (cells and header letters, padding blanks included), and of the single header words `unused` with an odd arch count (`eapi` and `slot` with an even one) and `repo` always; in versionlist mode only the even versions in the top header. Bold needs colour (`-C` forces it on, otherwise a terminal without `NO_COLOR`); without colour the output is the plain table. Only the bold is coloured, with `eixview::paint` escapes: the host's full palette (keyword greens, blue `cp:`, yellow repo, arch-status header colours needing `profiles.desc` stability data, eapi banned/deprecated repo data) is deliberately not mapped. Capture: `t10-capture.txt` (rules 3-4).

## fn shadowed
- The "unused" column is `#` when newer versions (same slot unless `-S`, not masked, with keywords) cover every non-`-` keyword; a stable `arch` of the newer covers `~arch` of the older, not the reverse.
- Deliberate difference: the original joins the per-slot answers slot by slot and so can put a mark on the wrong row when slots interleave; sestante marks the right row.
- Not implemented: multi-slot `-T versionlist` separator interleaving (prints an aligned table without the host's extra rules). `-O` accepted and ignored (all repositories are always shown). A package with no version prints `No such package "x"` and exits 1.
- Masks come from `equery::vis::Vis`: package.mask of the repositories, the profile chain and the user, less package.unmask.
