# crates/portuale/src/ebuild_merge/contents_index.rs
One package's `CONTENTS` as an index, for every "does this package own that path?" question of merge and unmerge.

## struct ContentsIndex
- Portage: `dblink.isowner()` and `_match_contents()` (`vartree.py:3469-3571`): the exact path first, else the same basename under a recorded parent that is the same live directory by `(dev, ino)`. Portage memoizes both maps per `dblink`; the index is the same idea, so a question costs a lookup instead of a scan of the text.
- Written in the 2026-12-27 review to replace `owns_path`, `owns_path_pf`, `contents_isowner`, `contents_match_contents`, `recorded_parent_inodes`, `contents_text_owns` and `contents_text_node_type`, which parsed the text again at each call (#1321, #381). Their grounding stays in `installed_instance.md`.
- The first record of a path wins when a list names it twice.
- Implicit parent directories are not materialised: a real merge records every ancestor.
