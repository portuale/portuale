# crates/portage-repo/src/tests/tests_p844.rs
Unit tests for the end-state rule of blocker removals (backlog #844).

## module
- Three tests over `hermetic_root`: removable consumer unmerged before its provider (`blk`, `b44`), kept consumer makes the plan take `p838blk-1` (`blkw`), kept consumer with no older owner refused with the action (`b44w`, `b44b`). Mutation-checked: inserting the row at the end, flipping kept/removable and disabling the older-owner retry each turn one of them red. `req.selective = true` matters: a world package a `--update` request names would otherwise be merged again and hide the plan.
