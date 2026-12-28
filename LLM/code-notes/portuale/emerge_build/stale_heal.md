# crates/portuale/src/emerge_build/stale_heal.rs
Rebuilding what a failed build was compiled against.

## fn heal_stale_pins
- Called from `build_one_source_entry` only when a build phase failed (`: build failed (`); setup errors (clean, Manifest) are not retried. The build is attempted at most twice, so there is no loop, and a rebuild that itself fails ends the heal: the caller reports the original failure.
- Reads the failed entry's `DEPEND`/`BDEPEND`/`RDEPEND` from `dep_input`, reduced with its USE. An entry without `dep_input` heals nothing.
- Each stale package is rebuilt from source at its installed version (`GraphEntry::installed_rebuild`, a bare `Reinstall` row) and merged before the retry. A version that is no longer in the tree cannot be rebuilt: the heal stops and the original failure stands.
- The merge runs from the build worker, beside the scheduler's own merges. They serialize on the VDB lock, as a Portage merge beside a portuale one does.
- Covers the captured serial path and `-jN`. The foreground serial path (`SourceEngine`, `merge_one_source_entry`) calls it too (#1036): a failure before the merge hook (a `Cell` set by the `Installing` hook tells a build failure from a merge failure) heals, cleans the build directory and runs the build and merge once more.
- `heal_stale_pins_before_plan` (#1037) runs once at the start of `run_source_merge`: it takes the stale pinned closure of every source entry that builds, skips packages the plan builds itself, and rebuilds the rest before the first build. A rebuild that fails is reported and the plan goes on; the build that needs it fails and heals again. Measured before it was written: `stale_pinned_closure` over every installed package of the `state-pre` of the 28 fs-test runs of 2026-12-01..12-12 that kept one, under `/Portuale`, flagged `llvm-core/clang-23.1.7-r1` in 19 of them (the real stale clang that broke openmp) and nothing else in any of the 28, over about 2229 packages each: no false positive.

## fn rebuild_stale
2026-12-28 (opencode review 005): counts its own packages. It reused the counter of the first plan entry, so `emerge.log` got a second `(1 of N)` start.
