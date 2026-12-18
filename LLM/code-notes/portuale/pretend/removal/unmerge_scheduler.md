# crates/portuale/src/pretend/removal/unmerge_scheduler.rs
Parallel unmerge scheduling and its symlink-to-directory dependency edges.

## module
- Portage 3.0.84 1073/1074 add `_emerge/UnmergeScheduler.py`: each package is
  an async `PackageUninstall`, waiting on prerequisite cpvs, with `failures`
  and `remaining` reporting. Portuale has no asyncio task graph; the Rust
  scheduler runs packages on scoped threads under an `mrg_director`
  `SchedulerPolicy` (same `--jobs`/`--load-average` predicate as the build
  scheduler), and 1071's `fs_lock_group` wraps the whole run.

## struct UnmergeScheduler
- `new` expands prerequisites through packages outside `cpvs` to their selected
  prerequisites (memoized; `deps` assumed cycle-free), keeps `waiting` for
  every selected cpv, `waiters` in input order, and `ready` as the input-order
  cpvs with no prerequisites. Matches upstream
  `test_unmerge_scheduler.py::test_prerequisites`.
- `remaining()` reports input-order cpvs never started (failed packages count
  as started, like Portage's `_tasks.values()` check).
- `run_unmerge_scheduler` dispatches ready cpvs while not halted, in-flight
  count is under the policy and `should_start` allows another (first always
  allowed); on a failure it starts nothing new, drains in-flight tasks, and
  records `UnmergeFailure { cpv, returncode: 1, log_path }`. The worker supplies
  progress through `on_start`.
- Tests: prerequisite expansion, failure stops C after B fails, symlink deps
  expected result `{"A":{"C"},"B":{"A"},"D":{"X"},"X":{"A"}}`.

## fn symlink_deps
- Ports `UnmergeScheduler._symlink_deps` (1074): `link_owners` is built from
  each selected package's `CONTENTS` symlink entries whose live root-joined
  path is a directory; `owners_above` memoizes recursive parent walks; a package
  with files beneath a symlink adds that symlink's owner as waiting for it
  unless the owner already transitively waits for the package. Entries outside
  `cpvs` (like `X` in the test) are preserved.

## fn task_exited
- A failed task keeps its own `returncode` (`UnmergeTaskResult::returncode`); Portage's `UnmergeScheduler` returns `failures[0][1]`, not a fixed 1.
