# crates/portuale-agent/src/runner.rs
The FIFO job runner: one job at a time, each in its own PTY.

## struct Runner / struct Shared
- `Runner::views` is an `Arc<Views>` rather than a plain `Views` because the worker thread also needs the view table: pruning must know which jobs have an open view. The public `views()` accessor still hands out `&Views`.
- `Shared::retention` is the rule the worker applies. It is `None` for every constructor that predates `adopt_with_retention`, so the existing tests and `portuale-agent run` keep their behaviour with no pruning at all.

## fn adopt / fn adopt_with_retention
- `adopt` is now a thin `None` wrapper; the real constructor takes the optional rule. Startup order is: scan the job root, take the open-view guard (empty, because the socket server does not exist yet), take the state lock, install the scan's `known`/`finished`/queue, then prune.
- The view table is created before the scan so this block and the worker share one registry. Taking the view guard before the state lock is deliberate: `Views::produce` takes the registry lock and then asks the runner for the running emulator (state lock), so the only safe order anywhere in this file is registry → state.
- Pruning at startup can remove many directories while both locks are held. That is acceptable because no client exists yet; the notifying worker is not running.

## fn dispatch / fn prune_finished
- Pruning happens after `finished.insert`, inside the same state-lock block. Holding the state lock through `prune` means no job can start, end or be reattached between the live check and the removal; holding the `OpenJobs` guard means no view can open either.
- `live` is the open views plus the running job plus every queued `Work` entry. Terminal `known` jobs are deliberately not live: `prune` itself refuses to touch a record that is not terminal, and a finished job must be removable.
- Removed ids leave `known` and `finished` together, so `wait` and `cancel` stop answering for a job whose directory is gone instead of failing on a missing file.

## Locking summary
- `state` → nothing else. `registry` → `state` when a frame needs the live emulator. No path takes `state` and then `registry`; `prune_finished` is only ever reached with both already held in the registry → state order.
