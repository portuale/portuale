# crates/portage-repo/src/resolve/contested.rs

## fn add_contested_updates
- Reads the skipped updates off the finished plan: for each merged package, the newest usable version in its slot that one requester (all its atoms) accepts and another refuses. Until 2026-12-28 the rows came only from the direct slot solve of the last pass, so a package settled in an earlier pass was lost (backlog #1237, `x-2`), `--nodeps` said nothing (backlog #1285), and the six argument orders of `blk0a blk0b blk0c` printed three different warnings for one plan. Portage's warning depends on the order in the same way; ours does not, on purpose (charter property 5).
- A slot with a row from an installed consumer keeps its rows: an installed package's atoms are not in `slot_pullers`.
- Both ends of one package's range (`>=x-0.26 <x-1`) are not a disagreement (backlog #236).

## fn mark_skipped_binaries
- One place labels the skipped instance `(binary)` for every producer of rows, when this run would have used the binary package (backlog #1230).
