# portage-repo/mask_notices

## struct MaskNotices
- #1279, #1280: Portage's `_masked_license_updates` and `_masked_installed` (`depgraph.py`, `display_problems`). Both solvers fill it; the pubgrub bridge printed neither before.
- An installed package keeps only the `package.mask` and license reasons: `Package._eval_visibility` drops KEYWORDS, PROPERTIES and RESTRICT for it. The license is the recorded one, decided by the recorded USE.
- A set member that no ebuild satisfies has no row in the plan (it is in `missing_args`), yet its installed package may be masked: `kept_without_a_row` adds it.
- A license holds an update back only when nothing else masks it (`license_masked_only`) and it is in the slot of the selected version (`_check_masks`).
