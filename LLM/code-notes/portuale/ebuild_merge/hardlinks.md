# crates/portuale/src/ebuild_merge/hardlinks.rs
Keeping the image's hard links on the merged filesystem (#1117).

## type Hardlinks
- Portage keeps `dblink._hardlink_merge_map`, keyed by the source's `(st_dev, st_ino)`, listing the destinations already merged (`vartree.py:1982,5907-5926`). Candidates may sit on several filesystems, so each is tried in turn.
- Portage keys every regular file; only `st_nlink > 1` ones can be looked up again, so only those are recorded here.
- A config-protected write is recorded at its `._cfgNNNN_` path, which holds the new content; a later name may link to it. Portage does the same (`hardlink_candidates.append(mydest)` after `mydest` was diverted).
- Found on `/Portuale/2026-12-22T18:00:04-00:00`: `python_optimize`'s `--hardlink-dupes` `.pyc` pairs merged as two files.

## fn Hardlinks::install
- Portage `movefile`, `hardlink_candidates` branch (`movefile.py:314-360`): `os.link` to a temporary, then `rename`; `os.link` failures try the next candidate, then the plain move or copy.
- Before a destination is replaced through the image-hardlink branch, `drop_setid_bits_if_hardlinked(dest)` clears set-id bits on an old hard-linked inode (#1324); the plain-copy branch does the same inside `replace_file_atomic`.

## fn link_atomic
- One difference from Portage: each candidate must still have the inode recorded when it was written. Two image paths that reach one destination through a directory symlink can replace a candidate with other content before it is used.
- `rename(2)` returns success and keeps both names when old and new are links to one file (Portage would leave its temporary there), hence the unconditional `remove_file`.
