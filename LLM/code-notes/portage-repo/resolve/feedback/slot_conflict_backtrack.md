# crates/portage-repo/src/resolve/feedback/slot_conflict_backtrack.rs
Mask-feedback arm for the first conflicting slot's ranked choices.

## fn step_slot_conflict_backtrack
- C3: Portage `_slot_confict_backtrack` (one node per ranked choice, first conflicting slot only -- Portage `_feedback_slot_conflicts` takes `conflicts_data[0]`). The old bundled trial (highest child + every lower-alternative puller) is gone: puller-masking now happens only through a later pass's own missing-dep feedback, exactly like Portage, where a downgraded parent is abandoned via its unsatisfiable atom rather than pre-masked.
- Novelty mirrors the old trial-dedup, compared on the full entry (neg + reason, the same granularity the node-dedup uses): at least one group member new to the search state. A repeat with recomputed parents is a distinct state and explores -- the mask budget still caps it. An installed similar sibling is checked with its `[installed]` neg like the entry the backtracker writes.
- #297: Portage's `_process_slot_conflicts` also runs `_slot_operator_trigger_reinstalls` in the same pass, so the replace set rides the conflict's node (`infos` carries `config` and `slot conflict` together) instead of costing a separate restart once the masks settle.

## gate threading (#571)
- `SlotConflictMaskChoicesArgs` and both scan arg structs use `ctx.gate()`.

## fold_rebuild_scan display mirror (#608)
- Portage renders `r` from the one `_slot_operator_replace_installed` set
  (`_gen_reinstall_sets`), so every filing into the logic set needs its
  display mirror (`probe_replaced` -> `GraphResult::slot_operator_replaced`).
  `fold_rebuild_scan` assigned `slot_operator_replace_installed` without
  mirroring: in plain `-pvD p569pull` the scan files prov+virt (logic `rR`
  via the ABI edge, 1/20) while the conflict-ABI probe vetoes without
  `--update`, so the provider upgrade printed a plain `U` instead of `r U`.
  The fix extends `probe_replaced` with the post-drop scheduled set at the
  same site. Verified red-green by
  `tests_p563::plain_pull_mirrors_the_scan_filing_into_the_replace_display_set`.

## fn fold_rebuild_scan
- Backlog numbers removed from the comment (original text): The display mirror tracks the same filing: Portage renders `r` from the one `_slot_operator_replace_installed` set (`_gen_reinstall_sets`), so a provider the scan files (e.g. plain `-pvD` p569prov, whose installed child's slot atom matches the upgrade row) must tag like a probe-filed one. Without this the logic set has the cp while `probe_replaced` (and hence `GraphResult::slot_operator_replaced`) does not, and the upgrade prints a plain `U` (backlog #608).
