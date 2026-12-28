# crates/portage-repo/src/tests/user_patches.rs
`--binpkg-respect-user-patches` unit pins: the mask reason  and the notice.

## module (#509)
- Unit pins for the `--binpkg-respect-user-patches` filter, the `user patches` mask reason and the ignored-binaries notice. The black-box shapes live in the oracle (`LLM/evidence/2026-10-23-509/`) and the pmtest `test_509_*` pins.

## fn the_notice_has_one_block_per_reason
- The whole text of `render_ignored_binaries`.
