# crates/portage-repo/src/resolve/peel.rs
Context moved out of the code comments.

## module
- Backlog numbers removed from the comment (original text): Mask the other builds of a version that fail the same way (#805).

## fn builds_of
- Backlog #1070 bug A: returns each build's mask tag (`binary_build_tag`, `BUILD_ID@BUILD_TIME`) instead of its `BUILD_ID`, so `sibling_masks` compares and emits tags the binary-pool filter reads with the time. A local and a binhost build sharing a `BUILD_ID` are two siblings.
